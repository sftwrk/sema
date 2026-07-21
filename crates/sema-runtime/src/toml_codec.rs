use std::collections::BTreeMap;

use crate::value::Value;

const MAX_TOML_BYTES: usize = 1024 * 1024;
const MAX_TOML_DEPTH: usize = 32;
const MAX_TOML_VALUES: usize = 100_000;

pub(crate) fn parse(input: &str) -> Result<Value, String> {
    if input.len() > MAX_TOML_BYTES {
        return Err(format!(
            "TOML document exceeds the {MAX_TOML_BYTES}-byte limit"
        ));
    }
    let table = input
        .parse::<toml::Table>()
        .map_err(|error| error.to_string())?;
    let mut remaining = MAX_TOML_VALUES;
    table_value(table, 0, &mut remaining)
}

fn table_value(table: toml::Table, depth: usize, remaining: &mut usize) -> Result<Value, String> {
    bounded(depth, table.len(), remaining)?;
    let mut fields = BTreeMap::new();
    for (key, value) in table {
        fields.insert(key, value_into(value, depth + 1, remaining)?);
    }
    Ok(Value::dict(fields))
}

fn value_into(value: toml::Value, depth: usize, remaining: &mut usize) -> Result<Value, String> {
    if depth > MAX_TOML_DEPTH {
        return Err(format!(
            "TOML nesting exceeds the {MAX_TOML_DEPTH}-level limit"
        ));
    }
    Ok(match value {
        toml::Value::String(value) => Value::str(value),
        toml::Value::Integer(value) => Value::Int(value),
        toml::Value::Float(value) => Value::Float(value),
        toml::Value::Boolean(value) => Value::Bool(value),
        toml::Value::Datetime(value) => Value::str(value.to_string()),
        toml::Value::Array(values) => {
            bounded(depth, values.len(), remaining)?;
            Value::list(
                values
                    .into_iter()
                    .map(|value| value_into(value, depth + 1, remaining))
                    .collect::<Result<Vec<_>, _>>()?,
            )
        }
        toml::Value::Table(table) => table_value(table, depth, remaining)?,
    })
}

fn bounded(depth: usize, count: usize, remaining: &mut usize) -> Result<(), String> {
    if depth > MAX_TOML_DEPTH {
        return Err(format!(
            "TOML nesting exceeds the {MAX_TOML_DEPTH}-level limit"
        ));
    }
    *remaining = remaining
        .checked_sub(count)
        .ok_or_else(|| format!("TOML document exceeds the {MAX_TOML_VALUES}-value limit"))?;
    Ok(())
}
