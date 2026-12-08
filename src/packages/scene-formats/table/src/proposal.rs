//! The columns a CSV proposes, all editable once stored. One rule, with no
//! schema to confirm: ids from the headers, Number where every cell is a
//! number, Bool where every cell is `true` or `false`, and Text otherwise,
//! and the headers of a vector's or a colour's components merged into one
//! column.

use crate::{ColumnAlpha, ColumnDeclaration};
use runtime::operations::{
    CsvRows, csv_column_ids, csv_components, parse_bool_cell, parse_float_cell,
};
use slots::{Encoding, LeafType, SlotId, ValueType};
use utils::Result;

/// The columns a CSV's header proposes ([`CsvRows`] gives each its id).
/// Headers `<stem><separator><component>` - `position x`, `Position.Y`,
/// `position_z`, `positionW`, any case - merge into one column `<stem>`
/// when its components are complete and every cell of theirs reads as
/// one: `x y` a Vector2, `x y z` a Vector3, `x y z w` a Vector4, `r g b`
/// a Color, `r g b a` one with alpha. A header naming an element role
/// (`position`, `pos`, `color`, `colour`), merged or not, plays it when its
/// ValueType can (`Member::role_named_by`): a column of numbers named `color` plays none.
pub(crate) fn propose_columns(bytes: &[u8]) -> Result<Vec<ColumnDeclaration>> {
    let mut csv = CsvRows::read(bytes)?;
    let headers: Vec<String> = csv.header().iter().map(str::to_owned).collect();
    let ids = csv.ids().to_vec();
    let mut merges = merges_of(&headers, &ids)?;
    let number = Encoding::Number;
    let mut is_numeric = vec![true; headers.len()];
    let mut is_bool = vec![true; headers.len()];
    let mut floats = Vec::new();
    while let Some((_, record)) = csv.next_row()? {
        for ((cell, is_numeric), is_bool) in record.iter().zip(&mut is_numeric).zip(&mut is_bool) {
            floats.clear();
            *is_numeric &= parse_float_cell(&number, &[cell], &mut floats).is_ok();
            *is_bool &= parse_bool_cell(cell).is_ok();
        }
        merges.retain(|merge| {
            let parts: Vec<&str> = merge
                .positions
                .iter()
                .map(|&position| record.get(position).unwrap_or(""))
                .collect();
            floats.clear();
            parse_float_cell(&merge.encoding, &parts, &mut floats).is_ok()
        });
    }
    let mut columns = Vec::new();
    for (position, (header, id)) in headers.iter().zip(ids).enumerate() {
        let merge = merges
            .iter()
            .find(|merge| merge.positions.contains(&position));
        match merge {
            Some(merge) if merge.positions.iter().min() == Some(&position) => {
                columns.push(declaration(
                    merge.stem.clone(),
                    &merge.label,
                    &merge.encoding,
                ));
            }
            // Declared where its merge's first CSV column is.
            Some(_) => {}
            None => {
                // A CSV of no row is all numbers.
                let value_type = match (is_numeric.get(position), is_bool.get(position)) {
                    (Some(true), _) => ValueType::Number,
                    (_, Some(true)) => ValueType::Bool,
                    (Some(false) | None, Some(false) | None) => ValueType::Text,
                };
                columns.push(ColumnDeclaration {
                    label: (header != id.as_str()).then(|| header.clone()),
                    ..ColumnDeclaration::new(id, value_type)
                });
            }
        }
    }
    Ok(columns)
}

/// CSV columns that merge into one, if every cell of theirs reads as one.
struct Merge {
    stem: SlotId,
    /// The stem as its headers write it.
    label: String,
    encoding: Encoding,
    /// Of its components' CSV columns, in its components' order.
    positions: Vec<usize>,
}

/// What a merge can make, tried in this order for each stem: the longest
/// set of components first, and a stem merges once.
fn merged_types() -> [LeafType; 5] {
    [
        LeafType::single(ValueType::Vector4),
        LeafType::single(ValueType::Vector3),
        LeafType::single(ValueType::Vector2),
        LeafType::single(ValueType::Color).with_alpha(),
        LeafType::single(ValueType::Color),
    ]
}

/// The merges the header allows, before reading the cells: for each stem a
/// header id ends in a component after (`position` of `position_x`), the
/// first of [`merged_types`] whose every component's id is a header's -
/// under a stem no other header has as its id, which would collide.
fn merges_of(headers: &[String], ids: &[SlotId]) -> Result<Vec<Merge>> {
    let components: Vec<&str> = merged_types()
        .iter()
        .filter_map(|merged_type| merged_type.column_storage().ok())
        .filter_map(|held| csv_components(&held.encoding()))
        .flatten()
        .copied()
        .collect();
    let mut stems: Vec<&str> = Vec::new();
    for id in ids {
        if let Some((stem, component)) = id.as_str().rsplit_once('_')
            && components.contains(&component)
            && !stems.contains(&stem)
        {
            stems.push(stem);
        }
    }
    let mut merges = Vec::new();
    for stem in stems {
        let Ok(stem) = SlotId::new(stem) else {
            continue;
        };
        if ids.contains(&stem) {
            continue;
        }
        for merged_type in merged_types() {
            let encoding = merged_type.column_storage()?.encoding();
            let positions: Option<Vec<usize>> = csv_column_ids(&stem, &encoding)?
                .iter()
                .map(|component| ids.iter().position(|id| id == component))
                .collect();
            if let Some(positions) = positions
                && let Some(first) = positions.first().and_then(|&first| headers.get(first))
            {
                merges.push(Merge {
                    label: stem_of(first).to_owned(),
                    stem,
                    encoding,
                    positions,
                });
                break;
            }
        }
    }
    Ok(merges)
}

/// `header` without its component and the separator before it: `Position`
/// of `Position.X`.
fn stem_of(header: &str) -> &str {
    let is_separator = |character: char| !character.is_ascii_alphanumeric();
    let header = header.trim_end_matches(is_separator);
    let component_start = header
        .char_indices()
        .next_back()
        .map_or(0, |(start, _)| start);
    header[..component_start].trim_end_matches(is_separator)
}

/// A column `id` of `encoding`, labelled `label` when it is not `id`.
fn declaration(id: SlotId, label: &str, encoding: &Encoding) -> ColumnDeclaration {
    ColumnDeclaration {
        // A CSV holds straight colours, as a picker shows them.
        alpha: ColumnAlpha::for_value_type(
            encoding.value_type(),
            encoding.has_alpha().then_some(ColumnAlpha::Straight),
        ),
        label: (label != id.as_str()).then(|| label.to_owned()),
        ..ColumnDeclaration::new(id, encoding.value_type())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{ElementRole, Role};

    fn columns(csv: &str) -> Vec<ColumnDeclaration> {
        propose_columns(csv.as_bytes()).unwrap()
    }

    /// Each column's id, ValueType and alpha.
    fn shapes(csv: &str) -> Vec<(String, ValueType, Option<ColumnAlpha>)> {
        columns(csv)
            .into_iter()
            .map(|column| (column.id.to_string(), column.value_type, column.alpha))
            .collect()
    }

    fn shape(id: &str, value_type: ValueType) -> (String, ValueType, Option<ColumnAlpha>) {
        (
            id.to_owned(),
            value_type,
            ColumnAlpha::for_value_type(value_type, None),
        )
    }

    #[test]
    fn ids_come_from_the_headers_kept_apart_when_they_collide() {
        let ids: Vec<String> = columns("Word Weight,word_weight,  Count \n1,2,3\n")
            .into_iter()
            .map(|column| column.id.to_string())
            .collect();
        assert_eq!(ids, ["word_weight", "word_weight_2", "count"]);
    }

    /// The header stays the column's label, so the user still sees it.
    #[test]
    fn a_header_that_is_not_an_id_becomes_the_label() {
        let columns = columns("Word Weight,count\n1,2\n");
        assert_eq!(columns[0].label.as_deref(), Some("Word Weight"));
        assert_eq!(columns[1].label, None);
    }

    #[test]
    fn a_column_is_a_number_only_when_every_cell_is_one() {
        let value_types: Vec<ValueType> = columns("word,weight,mixed\nstar,1.5,2\nwars,-3,n/a\n")
            .into_iter()
            .map(|column| column.value_type)
            .collect();
        assert_eq!(
            value_types,
            [ValueType::Text, ValueType::Number, ValueType::Text]
        );
    }

    /// What a spreadsheet writes, `TRUE`, reads as a truth value too.
    #[test]
    fn a_column_is_a_bool_only_when_every_cell_is_true_or_false() {
        let value_types: Vec<ValueType> = columns("shown,mixed\ntrue,true\nFALSE,1\n")
            .into_iter()
            .map(|column| column.value_type)
            .collect();
        assert_eq!(value_types, [ValueType::Bool, ValueType::Text]);
    }

    /// A header naming an element role plays it when its column can: numbers named `color` are no
    /// colour, nor words named `opacity` an opacity.
    #[test]
    fn a_header_naming_an_element_role_plays_it_if_its_column_can() {
        let roles: Vec<Option<Role>> =
            columns("Opacity,ID,weight,colour,age,lifetime\n1,2,3,4,5,six\n")
                .into_iter()
                .map(|column| column.role)
                .collect();
        let age = Some(Role::Element(ElementRole::Age));
        assert_eq!(
            roles,
            [
                Some(Role::Element(ElementRole::Opacity)),
                None,
                None,
                None,
                age,
                None
            ]
        );
    }

    #[test]
    fn a_complete_set_of_components_merges_into_a_vector() {
        assert_eq!(
            shapes("p x,p y,q x,q y,q z,s x,s y,s z,s w\n1,2,3,4,5,6,7,8,9\n"),
            [
                shape("p", ValueType::Vector2),
                shape("q", ValueType::Vector3),
                shape("s", ValueType::Vector4)
            ]
        );
    }

    #[test]
    fn any_separator_and_case_merges() {
        assert_eq!(
            shapes("a.x,a.y,B_X,B_Y,cX,cY\n1,2,3,4,5,6\n"),
            [
                shape("a", ValueType::Vector2),
                shape("b", ValueType::Vector2),
                shape("c", ValueType::Vector2)
            ]
        );
    }

    /// Its stem as written stays its label.
    #[test]
    fn a_merged_column_is_named_by_its_stem() {
        let columns = columns("Target Position.X,Target Position.Y\n1,2\n");
        assert_eq!(columns[0].id.as_str(), "target_position");
        assert_eq!(columns[0].label.as_deref(), Some("Target Position"));
    }

    /// Wherever its components are, it sits where its first one was.
    #[test]
    fn components_merge_wherever_they_are() {
        assert_eq!(
            shapes("p y,name,p x\n1,star,2\n"),
            [
                shape("p", ValueType::Vector2),
                shape("name", ValueType::Text)
            ]
        );
    }

    #[test]
    fn an_incomplete_set_does_not_merge() {
        assert_eq!(
            shapes("p x,q x,q z\n1,2,3\n"),
            [
                shape("p_x", ValueType::Number),
                shape("q_x", ValueType::Number),
                shape("q_z", ValueType::Number)
            ]
        );
    }

    #[test]
    fn components_without_a_stem_do_not_merge() {
        assert_eq!(
            shapes("x,y\n1,2\n"),
            [shape("x", ValueType::Number), shape("y", ValueType::Number)]
        );
    }

    #[test]
    fn components_whose_cells_are_not_all_numbers_do_not_merge() {
        assert_eq!(
            shapes("p x,p y\n1,2\n3,n/a\n"),
            [
                shape("p_x", ValueType::Number),
                shape("p_y", ValueType::Text)
            ]
        );
    }

    /// The column would collide with the header's own.
    #[test]
    fn a_stem_another_header_is_named_does_not_merge() {
        assert_eq!(
            shapes("p,p x,p y\n1,2,3\n"),
            [
                shape("p", ValueType::Number),
                shape("p_x", ValueType::Number),
                shape("p_y", ValueType::Number)
            ]
        );
    }

    #[test]
    fn red_green_blue_merge_into_a_colour_with_alpha_when_it_has_one() {
        assert_eq!(
            shapes("tint r,tint g,tint b,c r,c g,c b,c a\n1,0.5,0,0,0,1,0.5\n"),
            [
                shape("tint", ValueType::Color),
                (
                    "c".to_owned(),
                    ValueType::Color,
                    Some(ColumnAlpha::Straight)
                )
            ]
        );
    }

    /// What a colour reads: a CSV's 0-255 colours stay numbers.
    #[test]
    fn red_green_blue_outside_0_to_1_do_not_merge() {
        assert_eq!(
            shapes("c r,c g,c b\n255,0,0\n"),
            [
                shape("c_r", ValueType::Number),
                shape("c_g", ValueType::Number),
                shape("c_b", ValueType::Number)
            ]
        );
    }

    #[test]
    fn a_merged_column_plays_the_role_its_stem_names_only() {
        let roles: Vec<Option<Role>> = columns(
            "position x,position y,colour r,colour g,colour b,offset x,offset y,pos x,pos y\n0,0,0,0,0,0,0,0,0\n",
        )
        .into_iter()
        .map(|column| column.role)
        .collect();
        let position = Some(Role::Element(ElementRole::Position));
        assert_eq!(
            roles,
            [
                position.clone(),
                Some(Role::Element(ElementRole::Color)),
                None,
                position
            ]
        );
    }
}
