//! Plugin UI's figures (docs/dev/plugin-ui.md, Elements): the `meter`,
//! `sparkline`, and `table` elements as both apps draw them, read
//! defensively as the iOS app read them.
use serde::Serialize;
use serde_json::Value;

fn some_text(value: &Value) -> Option<String> {
    value.as_str().filter(|t| !t.is_empty()).map(str::to_owned)
}

/// A `meter`: a title, its figure at the end of the line, a thin bar filled
/// to `value` (0 to 1), and a quieter caption; `compact` is a section's
/// title-line gauge. `spoken` is what a screen reader says.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Meter {
    pub title: String,
    pub value: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    pub compact: bool,
    pub spoken: String,
}

pub fn meter(node: &Value) -> Meter {
    let title = node["title"].as_str().unwrap_or("").to_owned();
    let value = node["value"]
        .as_f64()
        .filter(|v| v.is_finite())
        .map_or(0.0, |v| v.clamp(0.0, 1.0));
    let text = some_text(&node["text"]);
    let figure = text
        .clone()
        .unwrap_or_else(|| format!("{}%", (value * 100.0).round() as i64));
    Meter {
        spoken: format!("{title}, {figure}"),
        title,
        value,
        text,
        caption: some_text(&node["caption"]),
        tone: some_text(&node["tone"]),
        compact: node["style"] == "compact",
    }
}

/// The most points a sparkline draws: its newest.
pub const SPARK_POINTS: usize = 240;

/// A `sparkline`: its points' heights from 0 to 1 (`null` a gap), oldest
/// first, scaled to `max`, else the largest point, else 1; `bars` draws one
/// bar per point, else a line through each unbroken run.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sparkline {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Its points as given, oldest first, `null` a gap.
    pub points: Vec<Option<f64>>,
    /// What the top of the box stands for.
    pub scale: f64,
    pub heights: Vec<Option<f64>>,
    /// The line's unbroken runs, each its points' places.
    pub runs: Vec<Vec<u32>>,
    pub bars: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
}

pub fn sparkline(node: &Value) -> Sparkline {
    let all = node["points"].as_array().map_or(&[][..], Vec::as_slice);
    let points: Vec<Option<f64>> = all[all.len().saturating_sub(SPARK_POINTS)..]
        .iter()
        .map(|p| p.as_f64().filter(|p| p.is_finite()))
        .collect();
    let largest = points.iter().flatten().copied().fold(0.0, f64::max);
    let scale = node["max"]
        .as_f64()
        .filter(|m| m.is_finite() && *m > 0.0)
        .unwrap_or(if largest > 0.0 { largest } else { 1.0 });
    let mut runs: Vec<Vec<u32>> = Vec::new();
    let mut run = Vec::new();
    for (at, point) in points.iter().enumerate() {
        if point.is_some() {
            run.push(at as u32);
        } else if !run.is_empty() {
            runs.push(std::mem::take(&mut run));
        }
    }
    if !run.is_empty() {
        runs.push(run);
    }
    Sparkline {
        title: some_text(&node["title"]),
        heights: points
            .iter()
            .map(|p| p.map(|p| (p / scale).clamp(0.0, 1.0)))
            .collect(),
        points,
        scale,
        runs,
        bars: node["style"] == "bars",
        text: some_text(&node["text"]),
        caption: some_text(&node["caption"]),
        tone: some_text(&node["tone"]),
    }
}

/// The most columns and rows a table draws.
pub const TABLE_COLUMNS: usize = 8;
pub const TABLE_ROWS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Column {
    pub label: String,
    /// `align: end`: figures, end-aligned in mono.
    pub end: bool,
}

/// A cell: a string, or a span with its tone, mono, and faint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Cell {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    pub mono: bool,
    pub faint: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// `tone: muted`: dimmed.
    pub muted: bool,
}

/// A `table` as drawn at a width: `narrow: false` columns left out when
/// narrow, and each row's cells to its columns, a short row's filled blank.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Table {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
}

fn cell(value: Option<&Value>) -> Cell {
    let value = value.unwrap_or(&Value::Null);
    Cell {
        text: value
            .as_str()
            .or_else(|| value["text"].as_str())
            .unwrap_or("")
            .to_owned(),
        tone: some_text(&value["tone"]),
        mono: value["mono"] == true,
        faint: value["faint"] == true,
    }
}

pub fn table(node: &Value, narrow: bool) -> Table {
    let columns: Vec<(usize, Column)> = node["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .take(TABLE_COLUMNS)
        .enumerate()
        .filter(|(_, column)| !(narrow && column["narrow"] == false))
        .map(|(at, column)| {
            (
                at,
                Column {
                    label: column["label"].as_str().unwrap_or("").to_owned(),
                    end: column["align"] == "end",
                },
            )
        })
        .collect();
    let rows = node["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .take(TABLE_ROWS)
        .map(|row| {
            let cells = row["cells"].as_array().map_or(&[][..], Vec::as_slice);
            Row {
                cells: columns.iter().map(|(at, _)| cell(cells.get(*at))).collect(),
                muted: row["tone"] == "muted",
            }
        })
        .collect();
    Table {
        title: some_text(&node["title"]),
        columns: columns.into_iter().map(|(_, column)| column).collect(),
        rows,
        empty: some_text(&node["empty"]),
    }
}

/// [`meter`] of a node.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_meter"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiMeter))]
pub fn meter_json(node: &str) -> String {
    let node = serde_json::from_str(node).unwrap_or(Value::Null);
    serde_json::to_string(&meter(&node)).unwrap_or_default()
}

/// [`sparkline`] of a node.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_sparkline"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiSparkline))]
pub fn sparkline_json(node: &str) -> String {
    let node = serde_json::from_str(node).unwrap_or(Value::Null);
    serde_json::to_string(&sparkline(&node)).unwrap_or_default()
}

/// [`table`] of a node at a width.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_table"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiTable))]
pub fn table_json(node: &str, narrow: bool) -> String {
    let node = serde_json::from_str(node).unwrap_or(Value::Null);
    serde_json::to_string(&table(&node, narrow)).unwrap_or_default()
}
