use crate::audio::MultiChannelBufferData;
use crate::prelude::*;
use slots::prelude::{NumberValue, Value};

/// Calls `body` once per channel of its multi-channel audio input: a
/// function from a channel's buffer, its one parameter, to a buffer or a
/// Float value (one sample). See `57-PerChannel Decorator Node.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPerChannel {
    pub label: Option<String>,
    pub audio: InputPin<DtyMultiChannelBuffer>,
    pub body: FunctionId,
    pub roles: ForwardedRoles,
}

impl OpPerChannel {
    /// A call per channel, with the channel's buffer.
    fn plan(&self, ctx: &PlanContext<'_>) -> Result<CallPlan> {
        let audio_key = ctx.input_key(self.audio.from)?;
        let channels = ctx.resolve(&self.audio)?.into_channels();
        let count = channels.len();
        let calls = channels
            .into_iter()
            .enumerate()
            .map(|(index, channel)| {
                // Called per channel, so each keeps its own state, and keyed
                // per channel, so the body's ops run for each.
                PlannedCall::whole(
                    index,
                    vec![PlannedArgument::Data(KeyedData {
                        key: Key::of(&(audio_key, index)),
                        data: Data::Buffer(channel),
                    })],
                )
            })
            .collect();
        Ok(CallPlan::calls(Key::of(&count), calls, None))
    }
}

impl Execute for OpPerChannel {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let count = ctx.planned_call_count();
        let mut result_channels: Vec<Arc<Vec<f32>>> = Vec::with_capacity(count);
        for index in 0..count {
            let CallOutcome::Output(output) = ctx.make_planned_call(index)? else {
                return Ok(ExecuteOutcome::Pending);
            };
            match output.data {
                Data::Buffer(buffer) => result_channels.push(buffer),
                Data::Value(Value::Number(NumberValue(value))) => {
                    result_channels.push(Arc::new(vec![value as f32]))
                }
                _ => {
                    return Err(internal_error!(
                        "PerChannel: its body must return a Buffer or a Float value"
                    ));
                }
            }
        }

        Ok(ExecuteOutcome::Ready(vec![Data::MultiChannelBuffer(
            MultiChannelBufferData::new(result_channels)?,
        )]))
    }
}

impl OpTraits for OpPerChannel {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        config_key: |op, _| Ok(Key::of(op)),
        keying: Keying::Plan(Planner {
            // Called once per channel, the callee index being the channel's.
            callees: |op, _| Ok(Callees::Repeated(op.body)),
            argument_pins: |_| Vec::new(),
            forwarded_roles: |op| Some(&op.roles),
            reads_state: false,
            plan_changes_state: |_| false,
            plan: |op, ctx| op.plan(ctx),
        }),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
