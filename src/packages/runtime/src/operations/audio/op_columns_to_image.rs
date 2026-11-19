use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use slots::prelude::{NumberValue, Value};

/// Uploads columns of numbers (an audio Table's channels, their spectra, or
/// their volumes) to an `R32Float` texture so they can bind as an image, one
/// row per column: `width` = the columns' length, `height` = their count.
/// A column is a `Buffer<Number>` in F32, or a single Number, a column of
/// one. Raw values are uploaded as-is; any ISF-specific transforms
/// (centering, RGBA replication) happen in the shader sampling functions the
/// compiler generates. See `56-ISF Audio.md` and `111-Audio as Image Node.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpColumnsToImage {
    pub label: Option<String>,
    pub columns: Vec<UntypedInputPin>,
}

impl Execute for OpColumnsToImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let columns = self
            .columns
            .iter()
            .map(|column| ctx.resolve_data(column.from))
            .collect::<Result<Vec<_>>>()?;
        let (pixel_data, length) = rows_of(&columns)?;

        // TODO(Audio) the samples-as-width / channels-as-height layout is fixed for
        // now (matches ISF). Make it a config field on the op when a use case
        // wants a different layout (one row, interleaved, transposed, ...).
        let (width, height) = (length as u32, columns.len() as u32);
        let size = ImageSize::new(width, height)
            .context("the audio columns have no data to make an image of")
            .fix("give the audio nodes a sample count above 0")?;

        let texture = ctx.acquire_texture(&TextureSpec {
            size,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            mip_level_count: 1,
        })?;

        let bytes_per_row = width * size_of::<f32>() as u32; // 1 channel (R) of an f32
        ctx.shared
            .frame
            .write_texture(&texture, &pixel_data, bytes_per_row, size)?;

        Ok(ExecuteOutcome::Ready(vec![Data::Image(
            ImageData::from_gpu(
                ctx.output_key(0),
                texture,
                Encoding::Number(FloatWidth::F32),
            ),
        )]))
    }
}

impl OpTraits for OpColumnsToImage {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// The columns' f32 bytes, one after the other, and their one length.
/// Columns of several lengths, or of anything but numbers, are our bug: a
/// Table's producer gives its columns one length, and the compiler wires
/// only numbers here.
fn rows_of(columns: &[Data]) -> Result<(Vec<u8>, usize)> {
    let mut bytes = Vec::new();
    let mut length = None;
    for column in columns {
        let single;
        let row: &[f32] = match column {
            Data::Buffer(buffer) => buffer.elements::<f32>()?,
            Data::Value(Value::Number(NumberValue(value))) => {
                single = [*value as f32];
                &single
            }
            other => {
                return Err(internal_error!(
                    "a column to make an image of is a {}, not numbers",
                    <&str>::from(other)
                ));
            }
        };
        let first_length = *length.get_or_insert_with(|| {
            bytes.reserve_exact(columns.len() * std::mem::size_of_val(row));
            row.len()
        });
        if first_length != row.len() {
            return Err(internal_error!(
                "columns of several lengths make no image: {first_length} and {}",
                row.len()
            ));
        }
        bytes.extend_from_slice(bytemuck::cast_slice(row));
    }
    Ok((bytes, length.unwrap_or(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_of_several_lengths_are_refused() {
        let columns = [
            Data::Buffer(BufferData::from_cpu(Key::of(&0u8), vec![0.0f32; 4])),
            Data::Buffer(BufferData::from_cpu(Key::of(&1u8), vec![0.0f32; 5])),
        ];
        assert!(rows_of(&columns).is_err());
    }

    /// A volume per channel: each number a row of one pixel.
    #[test]
    fn a_number_is_a_column_of_one() {
        let columns = [
            Data::Value(Value::Number(NumberValue(0.5))),
            Data::Value(Value::Number(NumberValue(0.25))),
        ];
        let (bytes, length) = rows_of(&columns).unwrap();
        assert_eq!(bytemuck::pod_collect_to_vec::<u8, f32>(&bytes), [0.5, 0.25]);
        assert_eq!(length, 1);
    }
}
