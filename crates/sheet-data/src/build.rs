//! From a pivot's file to a [`Plan`] that can run: its columns found, its labels and formats filled
//! in, and the cells its filters read looked up.

use sheet_model::CellValue;
use sheet_model::files::{
    Aggregate, DataSource, DataType, FilterValue, InputValue, Op, Pivot, PivotField,
};

use crate::pivot::{Field, Filter, Measure, Plan, Sort};

/// A column of the source, with what is known of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub name: String,
    /// None in a workbook's table, whose cells can hold anything.
    pub kind: Option<DataType>,
    pub format: Option<String>,
}

impl Known {
    /// Whether it holds dates, by its type or, in a table, by how its cells show.
    fn holds_dates(&self) -> bool {
        let dated = matches!(self.format.as_deref(), Some("date" | "datetime"));
        self.kind == Some(DataType::Date) || self.kind.is_none() && dated
    }

    pub fn all(data: &DataSource) -> Vec<Self> {
        let each = data.columns.iter().map(|c| Self {
            name: c.name.clone(),
            kind: Some(c.kind),
            format: c.format.clone().or((c.kind == DataType::Date).then(|| "date".into())),
        });
        each.collect()
    }
}

/// Makes the plan, or says what is wrong with the pivot. `cell` gives the value of a cell or a name
/// that a filter reads, or why there is none.
pub fn plan(
    pivot: &Pivot,
    columns: &[Known],
    cell: &dyn Fn(&str) -> Result<CellValue, String>,
) -> Result<Plan, String> {
    let mut reads = Reading { source: &pivot.source, columns, names: Vec::new() };
    let mut fields = |fields: &[PivotField]| -> Result<Vec<Field>, String> {
        fields.iter().map(|field| reads.field(field)).collect()
    };
    let rows = fields(&pivot.rows)?;
    let across = fields(&pivot.columns)?;

    let mut values = Vec::new();
    for value in &pivot.values {
        let how = value.how;
        let (column, name) = match (&value.column, how) {
            (Some(name), _) => {
                let (place, known) = reads.column(name)?;
                adds_up(known, how)?;
                (Some(place), Some(known))
            }
            (None, Aggregate::Count) => (None, None),
            (None, _) => return Err("only a count can go without a column".into()),
        };
        values.push(Measure {
            column,
            how,
            label: value.label.clone().unwrap_or_else(|| label(how, name)),
            format: value.format.clone().or_else(|| format(how, name)),
        });
    }
    if values.is_empty() {
        return Err("it has no values to work out".into());
    }

    let mut filters = Vec::new();
    for filter in &pivot.filters {
        let (column, known) = reads.column(&filter.column)?;
        let value = |value| operands(value, known, cell);
        let first = value(&filter.value)?;
        let last = filter.to.as_ref().map(value).transpose()?;
        let many = matches!(filter.value, FilterValue::List(_))
            || matches!(filter.to, Some(FilterValue::List(_)));
        if many && !matches!(filter.op, Op::Equal | Op::NotEqual) {
            return Err(format!(
                "the filter on {} has a list, which only `equal` and `notEqual` can take",
                known.name
            ));
        }
        let ends = matches!(filter.op, Op::Between | Op::NotBetween);
        if ends != last.is_some() {
            return Err(match ends {
                true => format!("the filter on {} needs `to`, its upper end", known.name),
                false => format!("the filter on {} has a `to` it does not use", known.name),
            });
        }
        // A day without a time means all of it.
        let dated = |value: &FilterValue| {
            matches!(value, FilterValue::One(InputValue::Date { .. }))
                || matches!(value, FilterValue::List(all) if all.iter().all(|v| matches!(v, InputValue::Date { .. })))
        };
        let is_day = |value: &CellValue| matches!(value, CellValue::Number(n) if n.fract() == 0.0);
        let days = (known.holds_dates()
            || known.kind.is_none()
                && (dated(&filter.value) || filter.to.as_ref().is_some_and(dated)))
            && [&first, last.as_ref().unwrap_or(&None)].into_iter().flatten().flatten().all(is_day);
        let one = |op, values| Filter { column, op, values, to: None, days };
        filters.extend(match (filter.op, first, last) {
            (op, Some(values), None) => Some(one(op, values)),
            // An end that is left open does not limit.
            (Op::Between, Some(values), Some(None)) => Some(one(Op::GreaterOrEqual, values)),
            (Op::Between, None, Some(Some(values))) => Some(one(Op::LessOrEqual, values)),
            (op, Some(values), Some(Some(mut to))) => {
                Some(Filter { column, op, values, to: to.pop(), days })
            }
            _ => None,
        });
    }

    let sort = match &pivot.sort {
        None => None,
        Some(sort) => {
            let by = values.iter().position(|v| v.label.to_lowercase() == sort.by.to_lowercase());
            let value = by.ok_or_else(|| {
                let labels: Vec<_> = values.iter().map(|v| v.label.as_str()).collect();
                format!("it sorts by `{}`, and its values are {}", sort.by, labels.join(", "))
            })?;
            Some(Sort { value, descending: sort.descending })
        }
    };
    if pivot.top == Some(0) {
        return Err("`top` is 0, which would leave no rows".into());
    }
    Ok(Plan {
        reads: reads.names,
        rows,
        columns: across,
        values,
        filters,
        totals: pivot.totals,
        sort,
        top: pivot.top,
    })
}

struct Reading<'a> {
    source: &'a str,
    columns: &'a [Known],
    names: Vec<String>,
}

impl<'a> Reading<'a> {
    /// A column's place among those the plan reads.
    fn column(&mut self, name: &str) -> Result<(usize, &'a Known), String> {
        let columns = self.columns;
        let lower = name.to_lowercase();
        let known = columns.iter().find(|c| c.name.to_lowercase() == lower).ok_or_else(|| {
            let names: Vec<_> = columns.iter().map(|c| c.name.as_str()).collect();
            format!("{} has no column `{name}`; it has {}", self.source, names.join(", "))
        })?;
        let place = self.names.iter().position(|n| *n == known.name).unwrap_or_else(|| {
            self.names.push(known.name.clone());
            self.names.len() - 1
        });
        Ok((place, known))
    }

    fn field(&mut self, field: &PivotField) -> Result<Field, String> {
        let (column, known) = self.column(&field.column)?;
        if field.by.is_some() && known.kind.is_some_and(|kind| kind != DataType::Date) {
            return Err(format!("{} holds no dates, so it has no periods", known.name));
        }
        Ok(Field {
            column,
            by: field.by,
            label: field.label.clone().unwrap_or_else(|| known.name.clone()),
            format: known.format.clone(),
        })
    }
}

/// Whether a column's values can be worked out this way.
fn adds_up(column: &Known, how: Aggregate) -> Result<(), String> {
    let name = &column.name;
    match (column.kind, how) {
        (None | Some(DataType::Number), _) | (_, Aggregate::Count | Aggregate::Distinct) => Ok(()),
        (Some(DataType::Date), Aggregate::Sum | Aggregate::Share) => {
            Err(format!("{name} holds dates, which have no sum"))
        }
        (Some(DataType::Date), _) => Ok(()),
        (Some(DataType::Text | DataType::Boolean), _) => Err(format!(
            "{name} holds no numbers; use `count` or `distinct`, or change its type to `number`"
        )),
    }
}

fn label(how: Aggregate, column: Option<&Known>) -> String {
    header(how, column.map(|column| column.name.as_str()))
}

/// The header of a value that has no label.
pub fn header(how: Aggregate, column: Option<&str>) -> String {
    let Some(name) = column else { return "Rows".into() };
    match how {
        Aggregate::Sum => name.into(),
        Aggregate::Count => format!("Count of {name}"),
        Aggregate::Distinct => format!("Distinct count of {name}"),
        Aggregate::Average => format!("Average of {name}"),
        Aggregate::Min => format!("Min of {name}"),
        Aggregate::Max => format!("Max of {name}"),
        Aggregate::Share => format!("Share of {name}"),
    }
}

fn format(how: Aggregate, column: Option<&Known>) -> Option<String> {
    let own = column.and_then(|c| c.format.as_deref());
    let format = match (how, own) {
        (Aggregate::Count | Aggregate::Distinct, _) => "integer",
        (Aggregate::Share, _) => "percent1",
        // The mean of whole numbers is seldom one.
        (Aggregate::Average, Some("integer")) => "decimal1",
        (_, own) => own?,
    };
    Some(format.into())
}

/// What a filter compares with. None when the cell it reads is empty, which turns it off.
fn operands(
    value: &FilterValue,
    column: &Known,
    cell: &dyn Fn(&str) -> Result<CellValue, String>,
) -> Result<Option<Vec<CellValue>>, String> {
    let name = &column.name;
    let fit = |value: CellValue| match (value, column.kind) {
        // A text such as 2027 looks like a number once it is in a cell.
        (CellValue::Number(n), Some(DataType::Text)) => Ok(CellValue::Text(n.to_string())),
        (CellValue::Text(text), Some(DataType::Number | DataType::Date | DataType::Boolean)) => {
            Err(format!("the filter on {name} compares it with the text `{text}`"))
        }
        (CellValue::Bool(b), Some(DataType::Text)) => {
            Ok(CellValue::Text(if b { "TRUE" } else { "FALSE" }.into()))
        }
        (CellValue::Bool(b), Some(DataType::Number | DataType::Date)) => Err(format!(
            "the filter on {name} compares it with {}",
            if b { "TRUE" } else { "FALSE" }
        )),
        (CellValue::Number(n), Some(DataType::Boolean)) => {
            Err(format!("the filter on {name}, which is true or false, compares it with {n}"))
        }
        (value, _) => Ok(value),
    };
    let input = |value: &InputValue| match value {
        InputValue::Number(n) => CellValue::Number(*n),
        InputValue::Bool(b) => CellValue::Bool(*b),
        InputValue::Text(text) => CellValue::Text(text.clone()),
        InputValue::Date { date, .. } => CellValue::Number(date.serial()),
    };
    let input = |value: &InputValue| match (value, column.kind) {
        (InputValue::Date { date, .. }, Some(DataType::Text | DataType::Number)) => Err(format!(
            "the filter on {name} compares it with the date {date}, and it does not hold dates"
        )),
        _ => fit(input(value)),
    };
    match value {
        FilterValue::One(value) => Ok(Some(vec![input(value)?])),
        FilterValue::List(values) if values.is_empty() => {
            Err(format!("the filter on {name} has an empty list"))
        }
        FilterValue::List(values) => values.iter().map(input).collect::<Result<_, _>>().map(Some),
        FilterValue::Cell { cell: at } => match cell(at)? {
            CellValue::Blank => Ok(None),
            CellValue::Text(text) if text.is_empty() => Ok(None),
            CellValue::Error { error } => {
                Err(format!("the filter on {name} reads {at}, which holds {}", error.as_str()))
            }
            value => Ok(Some(vec![fit(value)?])),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::ErrorCode;

    fn columns() -> Vec<Known> {
        let known = |name: &str, kind, format: Option<&str>| Known {
            name: name.into(),
            kind: Some(kind),
            format: format.map(String::from),
        };
        vec![
            known("Day", DataType::Date, Some("date")),
            known("Station", DataType::Text, None),
            known("Rides", DataType::Number, Some("integer")),
            known("Active", DataType::Boolean, None),
        ]
    }

    /// The plan of a pivot with these fields. `B1` is empty, `B2` holds 2027, `B3` an error.
    fn made(fields: &str) -> Result<Plan, String> {
        let text = format!(
            r#"{{"version": 1, "name": "P", "source": "Rides", "at": "Summary!A1", {fields}}}"#
        );
        plan(&serde_json::from_str(&text).unwrap(), &columns(), &|at| match at {
            "S!B1" => Ok(CellValue::Blank),
            "S!B2" => Ok(CellValue::Number(2027.0)),
            "S!B3" => Ok(CellValue::error(ErrorCode::NotAvailable)),
            _ => Err(format!("there is no {at}")),
        })
    }

    #[test]
    fn labels_and_formats_come_from_the_columns() {
        let made = made(
            r#""rows": [{"column": "day", "by": "month"}], "values": [
                {"column": "Rides", "as": "sum"}, {"column": "Rides", "as": "average"},
                {"as": "count"}, {"column": "Day", "as": "max", "label": "Last day"},
                {"column": "Rides", "as": "share"}], "sort": {"by": "last day"}"#,
        )
        .unwrap();
        assert_eq!(made.reads, ["Day", "Rides"]);
        assert_eq!(made.rows[0].label, "Day");
        let values = made.values.iter().map(|v| (v.label.as_str(), v.format.as_deref().unwrap()));
        assert_eq!(
            values.collect::<Vec<_>>(),
            [
                ("Rides", "integer"),
                ("Average of Rides", "decimal1"),
                ("Rows", "integer"),
                ("Last day", "date"),
                ("Share of Rides", "percent1"),
            ]
        );
        assert_eq!(made.sort, Some(Sort { value: 3, descending: false }));
    }

    #[test]
    fn a_filter_reads_cells_and_an_empty_one_turns_it_off() {
        let filters = |filters: &str| {
            let made = made(&format!(r#""values": [{{"as": "count"}}], "filters": [{filters}]"#));
            made.map(|plan| plan.filters.into_iter().map(|f| (f.op, f.values, f.to)).collect())
        };
        let station = |value: &str| {
            filters(&format!(r#"{{"column": "Station", "op": "equal", "value": {value}}}"#))
        };
        assert_eq!(station(r#"{"ref": "S!B1"}"#), Ok(vec![]));
        let year = vec![CellValue::Text("2027".into())];
        assert_eq!(station(r#"{"ref": "S!B2"}"#), Ok(vec![(Op::Equal, year, None)]));
        assert!(station(r#"{"ref": "S!B3"}"#).unwrap_err().contains("S!B3, which holds #N/A"));
        assert!(station(r#"{"ref": "S!B9"}"#).unwrap_err().contains("no S!B9"));

        let rides = |from: &str, to: &str| {
            filters(&format!(
                r#"{{"column": "Rides", "op": "between", "value": {from}, "to": {to}}}"#
            ))
        };
        let empty = r#"{"ref": "S!B1"}"#;
        let (one, nine) = (CellValue::Number(1.0), CellValue::Number(9.0));
        assert_eq!(rides("1", "9"), Ok(vec![(Op::Between, vec![one.clone()], Some(nine.clone()))]));
        assert_eq!(rides("1", empty), Ok(vec![(Op::GreaterOrEqual, vec![one], None)]));
        assert_eq!(rides(empty, "9"), Ok(vec![(Op::LessOrEqual, vec![nine], None)]));
        assert_eq!(rides(empty, empty), Ok(vec![]));
        assert!(rides("[1, 2]", "9").unwrap_err().contains("has a list"));
        let active = |value: &str| {
            filters(&format!(r#"{{"column": "Active", "op": "equal", "value": {value}}}"#))
        };
        assert!(active("1").unwrap_err().contains("true or false, compares it with 1"));
        assert_eq!(active("true").unwrap().len(), 1);
        assert!(station(r#"{"date": "2027-01-01"}"#).unwrap_err().contains("does not hold dates"));
        assert!(rides("true", "9").unwrap_err().contains("compares it with TRUE"));
        let yes = vec![CellValue::Text("TRUE".into())];
        assert_eq!(station("true"), Ok(vec![(Op::Equal, yes, None)]));
        assert!(rides(r#""many""#, "9").unwrap_err().contains("the text `many`"));
    }

    #[test]
    fn a_date_without_a_time_means_the_whole_day() {
        let days = |from: &str, to: &str| {
            let plan = made(&format!(
                r#""values": [{{"as": "count"}}], "filters": [{{"column": "Day", "op": "between",
                    "value": {{"date": "{from}"}}, "to": {{"date": "{to}"}}}}]"#
            ));
            plan.unwrap().filters[0].days
        };
        let table = [Known { name: "Day".into(), kind: None, format: None }];
        let open = |format: Option<&str>, to: &str| {
            let text = format!(
                r#"{{"version": 1, "name": "P", "source": "T", "at": "S!A1", "values": [{{"as": "count"}}],
                    "filters": [{{"column": "Day", "op": "between", "value": {{"ref": "S!B1"}}, "to": {to}}}]}}"#
            );
            let table = table.clone().map(|c| Known { format: format.map(String::from), ..c });
            let cell = |_: &str| Ok(CellValue::Number(46_388.0));
            plan(&serde_json::from_str(&text).unwrap(), &table, &cell).unwrap().filters[0].days
        };
        assert!(open(None, r#"{"date": "2027-01-31"}"#));
        assert!(open(Some("datetime"), r#"{"ref": "S!B2"}"#));
        assert!(!open(None, r#"{"ref": "S!B2"}"#));
        assert!(days("2027-01-01", "2027-01-31"));
        assert!(!days("2027-01-01", "2027-01-31T12:00:00"));
    }

    #[test]
    fn what_cannot_be_worked_out_is_said() {
        let wrong = |fields: &str, says: &str| {
            let why = made(fields).unwrap_err();
            assert!(why.contains(says), "{why}");
        };
        let count = r#""values": [{"as": "count"}]"#;
        wrong(
            r#""values": [{"column": "Riders", "as": "sum"}]"#,
            "it has Day, Station, Rides, Active",
        );
        wrong(r#""values": [{"column": "Station", "as": "sum"}]"#, "Station holds no numbers");
        wrong(r#""values": [{"column": "Day", "as": "sum"}]"#, "dates, which have no sum");
        wrong(r#""values": [{"as": "sum"}]"#, "only a count");
        wrong(r#""values": []"#, "no values");
        wrong(&format!(r#"{count}, "rows": [{{"column": "Rides", "by": "year"}}]"#), "no dates");
        wrong(&format!(r#"{count}, "sort": {{"by": "Rides"}}"#), "its values are Rows");
        wrong(&format!(r#"{count}, "top": 0"#), "no rows");
        let filter = |rest: &str| format!(r#"{count}, "filters": [{{"column": "Rides", {rest}}}]"#);
        wrong(&filter(r#""op": "between", "value": 1"#), "needs `to`");
        wrong(&filter(r#""op": "less", "value": 1, "to": 2"#), "does not use");
        wrong(&filter(r#""op": "equal", "value": []"#), "an empty list");
    }
}
