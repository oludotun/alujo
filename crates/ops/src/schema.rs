//! Operation envelopes live here. Nested payloads come directly from the same
//! serde records that ops::edit reads. All consumers walk the resulting schema.
use crate::{Result, model::*, ops::bad};
use schemars::{JsonSchema, generate::SchemaSettings};
use serde_json::{Value, json};
use std::fmt::Write;

struct Field {
    key: &'static str,
    schema: Value,
    required: bool,
}

fn field(key: &'static str, schema: Value) -> Field {
    Field {
        key,
        schema,
        required: true,
    }
}

impl Field {
    fn optional(mut self, omission: &str) -> Self {
        self.required = false;
        self.schema["x-omitted"] = json!(omission);
        self
    }
}

fn string(key: &'static str, example: &str) -> Field {
    field(
        key,
        json!({"type":"string","minLength":1,"examples":[example]}),
    )
}

const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn id(key: &'static str, prefix: &str, suffix: &str) -> Field {
    if prefix == "ast" {
        return field(
            key,
            json!({"type":"string","pattern":"^[a-fA-F0-9]{64}$","examples":[HASH]}),
        );
    }
    field(
        key,
        json!({"type":"string","pattern":format!("^{prefix}_[a-z0-9_]{{1,24}}$"),
            "examples":[format!("{prefix}_{suffix}")]}),
    )
}

fn integer(key: &'static str, example: i64) -> Field {
    field(key, json!({"type":"integer","examples":[example]}))
}

fn switch(key: &'static str) -> Field {
    field(
        key,
        json!({"type":"boolean","default":false,"examples":[true]}),
    )
    .optional("false")
}

fn payload<T: JsonSchema>(key: &'static str, example: Value) -> Field {
    let mut settings = SchemaSettings::draft2020_12();
    settings.inline_subschemas = true;
    let mut schema = json!(settings.into_generator().root_schema_for::<T>());
    schema.as_object_mut().unwrap().remove("$schema");
    schema["examples"] = json!([example]);
    field(key, schema)
}

// Only these fields of Project can be patched directly.
#[derive(JsonSchema, Default, serde::Serialize)]
struct Settings {
    name: String,
    length: i64,
    seed: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pan_law: String,
}

fn settings() -> Field {
    let mut v = object::<Settings>(json!({"name":"Demo","length":61440,"seed":7}));
    v.schema.as_object_mut().unwrap().remove("required");
    v.schema["additionalProperties"] = json!(false);
    v.optional("keep current settings")
}

fn object<T: JsonSchema + Default + serde::Serialize>(patch: Value) -> Field {
    let mut example = json!(T::default());
    example
        .as_object_mut()
        .unwrap()
        .extend(patch.as_object().unwrap().clone());
    payload::<T>("value", example)
}

fn changes<T: JsonSchema>(patch: Value) -> Field {
    let mut result = payload::<T>("value", patch);
    // Record defaults describe construction. Applying them to a patch would
    // reset existing fields, including a track's device chain.
    for property in result.schema["properties"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        property["x-omitted"] = json!("unchanged");
    }
    result.optional("no overrides")
}

fn lane() -> Field {
    let mut v =
        object::<Lane>(json!({"target":"trk_a","param":"gain_db","points":[Point::default()]}));
    v.schema["required"] = json!(["target", "points"]);
    v.schema["properties"]["points"]["minItems"] = json!(1);
    v
}

fn timeline<T: JsonSchema + Default + serde::Serialize>(empty_allowed: bool) -> Field {
    let mut v = payload::<Vec<T>>("value", json!([T::default()]));
    if !empty_allowed {
        v.schema["minItems"] = json!(1);
    }
    v
}

fn target(prefix: &str) -> Field {
    id("id", prefix, "a")
}
fn fresh(prefix: &str) -> Field {
    id("id", prefix, "new").optional("allocate ID")
}
fn copy(prefix: &str) -> Field {
    id("new_id", prefix, "copy").optional("allocate ID")
}
fn track() -> Field {
    string("track", "trk_a")
}
fn index() -> Field {
    integer("index", 0).optional("append")
}
fn at() -> Field {
    integer("at", 0).optional("0")
}
fn length() -> Field {
    integer("length", 61440).optional("through end")
}
fn note_text() -> Field {
    string("text", "C4:w").optional("use notes")
}
fn notes() -> Field {
    payload::<Vec<Note>>("notes", json!([Note::default()])).optional("use text")
}
fn history() -> Field {
    integer("batch", 1).optional("latest matching revision")
}

macro_rules! operations {
    ($($op:literal => $description:literal [$($arg:expr),*]),+ $(,)?) => {
        pub const OPS: &[&str] = &[$($op),+];
        fn operation(name:&str) -> Result<Value> {
            match name {
                $($op => Ok(envelope($op, $description, vec![$($arg),*])),)+
                _ => Err(bad("op","Unknown operation")),
            }
        }
    };
}

operations! {
    "project.set" => "Change project settings. Omitted fields keep their previous values." [settings()],
    "tempo.write" => "Replace the tempo map in tick order starting at zero. Linear ramps continue to the next point." [timeline::<Tempo>(false)],
    "meter.write" => "Replace time signatures in tick order starting at zero." [timeline::<Meter>(false)],
    "key.write" => "Replace keys in tick order starting at zero. C is pitch class zero." [timeline::<Key>(false)],
    "chord.write" => "Replace the chord list. An empty array clears it." [timeline::<Chord>(true)],
    "section.create" => "Add a named time span." [fresh("sec"),object::<Section>(json!({"name":"Verse"})).optional("record defaults")],
    "section.update" => "Change section fields." [target("sec"),changes::<Section>(json!({"name":"Intro"}))],
    "section.delete" => "Remove the section label." [target("sec")],
    "arrangement.move" => "Move a whole section to a one-based final bar, including clips, automation, chords, markers, tempo and meter. Use alone. Set fixed_tempo to keep tempo and meter in place." [target("sec"),integer("bar",2),switch("fixed_tempo")],
    "arrangement.duplicate" => "Insert an independent copy of a whole section and its music immediately after it. Use alone." [target("sec")],
    "section.move" => "Move the label only. Use arrangement.move for music." [target("sec"),changes::<Section>(json!({"at":15360}))],
    "section.duplicate" => "Copy only the label. Use arrangement.duplicate for music." [target("sec"),copy("sec"),changes::<Section>(json!({"name":"Verse 2"}))],
    "marker.create" => "Add a timeline marker." [fresh("mrk"),object::<Marker>(json!({"name":"Cue"})).optional("record defaults")],
    "marker.update" => "Change a marker." [target("mrk"),changes::<Marker>(json!({"at":15360}))],
    "marker.delete" => "Remove a marker." [target("mrk")],
    "track.create" => "Add a stereo track." [fresh("trk"),object::<Track>(json!({"name":"Keys"})).optional("record defaults")],
    "track.update" => "Change track settings." [target("trk"),changes::<Track>(json!({"gain_db":-3.0}))],
    "track.delete" => "Delete the track, chain and clips. Cascade also removes sends and repairs routing references." [target("trk"),switch("cascade")],
    "track.move" => "Change the track order or parent." [target("trk"),changes::<Track>(json!({"order":"b"}))],
    "track.route" => "Route to another track or master. Routing must remain acyclic." [target("trk"),changes::<Track>(json!({"output":"trk_b"}))],
    "track.duplicate" => "Copy the track, chain and clips. Clip content remains shared." [target("trk"),copy("trk"),changes::<Track>(json!({"name":"Double"}))],
    "send.create" => "Connect source and destination tracks." [fresh("snd"),send()],
    "send.update" => "Adjust a send." [target("snd"),changes::<Send>(json!({"gain_db":-6.0}))],
    "send.delete" => "Remove a send." [target("snd")],
    "clip.create" => "Place existing content on a track." [fresh("clp"),clip()],
    "clip.update" => "Change clip settings." [target("clp"),changes::<Clip>(json!({"mute":true}))],
    "clip.delete" => "Remove a clip, keeping its content." [target("clp")],
    "clip.move" => "Move a clip in time or between tracks." [target("clp"),changes::<Clip>(json!({"at":15360}))],
    "clip.resize" => "Set the clip duration." [target("clp"),changes::<Clip>(json!({"length":30720}))],
    "clip.split" => "Cut strictly inside the clip. Overrides affect the second half." [target("clp"),integer("at",15360),copy("clp"),changes::<Clip>(json!({"name":"Second"}))],
    "clip.duplicate" => "Place a linked copy after the source, then apply overrides." [target("clp"),copy("clp"),changes::<Clip>(json!({"name":"Copy"}))],
    "clip.link" => "Point at existing content." [target("clp"),id("content","cnt","b")],
    "clip.unlink" => "Create an independent content copy." [target("clp")],
    "content.create" => "Create reusable note or audio content." [fresh("cnt"),object::<Content>(json!({})).optional("record defaults")],
    "content.update" => "Replace selected content fields. Maps replace in full." [target("cnt"),changes::<Content>(json!({"reverse":true}))],
    "content.delete" => "Remove unreferenced content." [target("cnt")],
    "pattern.place" => "Place linked phrases on a track. Define one or more bars per phrase using | and note text like C4+G4:q@90 r:q D4:h. Sequence terms accept optional semitone shift, repeat count, then gain dB. A+5*4@-3 plays A up five semitones four times at -3 dB. _*2 skips two bars. Split at meter changes." [track(),at(),field("patterns",json!({"type":"object","minProperties":1,"maxProperties":128,"additionalProperties":{"type":"string"},"examples":[{"A":"C4+E4:h G4:q r:q","B":"F4:h E4:h"}]})),string("sequence","A*4 B A+5*2@-3 _ B")],
    "notes.write" => "Replace notes starting in the selected span. Text takes precedence over the notes array." [target("cnt"),at(),length(),note_text(),notes()],
    "notes.add" => "Append notes relative to at. Text takes precedence over the notes array." [target("cnt"),at(),note_text(),notes()],
    "notes.update" => "Change one note in the content." [target("cnt"),id("note","not","a"),changes::<Note>(json!({"key":64}))],
    "notes.delete" => "Remove one note in the content." [target("cnt"),id("note","not","a")],
    "notes.transform" => "Transpose and shift notes starting in the selected span." [target("cnt"),at(),length(),integer("transpose",1).optional("0"),integer("shift",960).optional("0")],
    "device.insert" => "Insert in a track or master chain." [fresh("dev"),track(),index(),object::<Device>(json!({})).optional("record defaults")],
    "device.update" => "Change device fields. The params map replaces in full." [target("dev"),changes::<Device>(json!({"bypass":true}))],
    "device.remove" => "Remove a device and its automation." [target("dev")],
    "device.move" => "Detach, then insert in a track or master chain." [target("dev"),track(),index()],
    "device.replace" => "Replace a device while keeping its ID." [target("dev"),object::<Device>(json!({"kind":"eq"})).optional("record defaults")],
    "preset.load" => "Apply a saved or built-in preset." [target("dev"),string("name","keys")],
    "preset.save" => "Save device settings in the project." [target("dev"),string("name","My keys")],
    "param.set" => "Set one numeric device parameter." [target("dev"),string("param","cutoff"),field("value",json!({"type":"number","examples":[1200.0]}))],
    "param.automate" => "Create a track or device lane with strictly increasing point ticks." [fresh("lan"),lane()],
    "automation.splice" => "Replace a range of lane points starting at a zero-based index. Use remove=0 to insert." [target("lan"),integer("index",0),integer("remove",1),payload::<Vec<Point>>("points",json!([{"at":0,"value":0.25}]))],
    "automation.clear" => "Delete a lane." [target("lan")],
    "automation.thin" => "Remove exactly collinear intermediate points." [target("lan")],
    "asset.register" => "Register an asset by its hexadecimal hash at the project sample rate." [target("ast"),object::<Asset>(json!({"name":"Sample"}))],
    "asset.derive" => "Record the inputs to a bounced or resampled asset before replacing its sources." [target("ast"),track(),string("method","bounce")],
    "asset.relink" => "Replace metadata for an existing asset hash." [target("ast"),object::<Asset>(json!({"name":"Restored"}))],
    "history.undo" => "Reverse a matching edit. Must be alone in its batch." [history(),switch("by_author")],
    "history.redo" => "Reverse a matching undo. Must be alone in its batch." [integer("batch",2).optional("latest matching revision"),switch("by_author")],
    "comment.create" => "Pin feedback to a one-based bar, track or note in a clip. A section makes the bar relative to that section." [fresh("cmt"),payload::<Anchor>("target",json!({"kind":"bar","bar":1})),string("text","Check balance")],
    "comment.update" => "Edit feedback without moving its pin." [target("cmt"),string("text","Check the vocal")],
    "comment.repin" => "Attach feedback to a different target, including after deletion." [target("cmt"),payload::<Anchor>("target",json!({"kind":"track","track":"trk_a"}))],
    "comment.resolve" => "Mark feedback addressed." [target("cmt")],
    "comment.reopen" => "Return feedback to the open list." [target("cmt")],
    "comment.delete" => "Remove one comment." [target("cmt")],
    "comment.ripple" => "Move global bar pins after an all-track insertion or deletion. A negative delta removes time starting at at." [integer("at",0),integer("delta",61440)],
    "version.name" => "Label this batch revision." [string("name","Draft")]
}

fn send() -> Field {
    let mut v = object::<Send>(json!({"from":"trk_a","to":"trk_b"}));
    v.schema["required"] = json!(["from", "to"]);
    v
}
fn clip() -> Field {
    let mut v = object::<Clip>(json!({"track":"trk_a","content":"cnt_a"}));
    v.schema["required"] = json!(["track", "content"]);
    v
}

fn annotate(key: &str, node: &mut Value, example: &Value, owner: &str) {
    let kind = node["title"].as_str().unwrap_or(owner).to_owned();
    let unit = match key {
        "at" | "offset" | "length" | "loop_ticks" | "fade_in" | "fade_out" | "shift" => "ticks",
        "elapsed_frames" | "start" | "end" | "frames" | "start_frame" | "end_frame"
        | "loop_start" | "loop_end" => "frames",
        "transpose" => "semitones",
        "detune_cents" | "tune" | "vel_tune" | "wheel_tune" => "cents",
        "cutoff" | "rate" => "Hz",
        "bpm" => "beats/min",
        "index" => "zero-based position",
        "batch" => "revision",
        "root" if kind == "Region" => "MIDI key",
        "root" | "tonic" | "bass" => "pitch class",
        "key" | "lo" | "hi" => "MIDI key",
        k if k.ends_with("_db") => "dB",
        k if k.ends_with("_ms") => "ms",
        _ => "—",
    };
    node["x-unit"] = json!(unit);
    let bounds = match key {
        "at" | "offset" => Some((0, 2_000_000_000)),
        "length" if kind == "Settings" => Some((0, 2_000_000_000)),
        "length" | "loop_ticks" => Some((1, 2_000_000_000)),
        "transpose" => Some((-127, 127)),
        "gain_db" if kind != "Region" => Some((-144, 48)),
        "pan" | "pan_right" if kind == "Track" => Some((-1, 1)),
        "bpm" => Some((10, 999)),
        "root" if kind == "Region" => Some((0, 127)),
        "key" | "hi" | "lo" | "vel_hi" | "vel_lo" => Some((0, 127)),
        "root" | "tonic" | "bass" => Some((0, 11)),
        "velocity" | "chance" | "release_velocity" => Some((0, 1)),
        "detune_cents" => Some((-12000, 12000)),
        "numerator" => Some((1, 255)),
        "value" if node["type"] == "number" => Some((-1000000, 1000000)),
        _ => None,
    };
    if let Some((min, max)) = bounds {
        node["minimum"] = json!(min);
        node["maximum"] = json!(max);
    }
    match key {
        "pan_law" if kind == "Settings" => {
            node["enum"] = json!(["legacy", "constant_power"]);
            node["examples"] = json!(["constant_power"]);
            node["x-omitted"] = json!("unchanged");
        }
        "pan_mode" if kind == "Track" => {
            node["enum"] = json!(["balance", "stereo", "dual"]);
            node["examples"] = json!(["balance"]);
            if node["x-omitted"] != "unchanged" {
                node["default"] = json!("balance");
            }
        }
        "pan_right" if kind == "Track" => {
            node["examples"] = json!([1.0]);
            if node["x-omitted"] != "unchanged" {
                node["default"] = json!(1.0);
            }
        }
        "kind" if kind == "Track" => {
            node["enum"] = json!(["instrument", "audio", "group", "return", "midi"])
        }
        "kind" if kind == "Device" => {
            node["enum"] = json!([
                "synth",
                "drums",
                "sampler",
                "eq",
                "filter",
                "compressor",
                "gate",
                "limiter",
                "delay",
                "reverb",
                "saturator",
                "utility"
            ])
        }
        "denominator" => node["enum"] = json!([1, 2, 4, 8, 16, 32, 64]),
        "channels" => node["const"] = json!(2),
        "index" | "fade_in" | "fade_out" => node["minimum"] = json!(0),
        "batch" => node["minimum"] = json!(1),
        "params" => {
            node["additionalProperties"]["minimum"] = json!(-1000000);
            node["additionalProperties"]["maximum"] = json!(1000000);
        }
        _ => {}
    }
    if node.get("examples").is_none() && !(example.is_null() && matches!(key, "item" | "entry")) {
        node["examples"] = json!([example]);
    }
    if let Some(properties) = node.get_mut("properties").and_then(Value::as_object_mut) {
        for (k, p) in properties {
            let value = example.get(k).unwrap_or(&p["default"]).clone();
            if p["x-omitted"] == "unchanged" {
                p.as_object_mut().unwrap().remove("default");
            }
            annotate(k, p, &value, &kind);
        }
    }
    if let Some(items) = node.get_mut("items") {
        annotate(
            "item",
            items,
            &example[0],
            if key == "regions" { "Region" } else { &kind },
        );
    }
    if let Some(map) = node
        .get_mut("additionalProperties")
        .filter(|x| x.is_object())
    {
        annotate("entry", map, &Value::Null, &kind);
    }
}

fn envelope(name: &str, description: &str, fields: Vec<Field>) -> Value {
    let mut properties = json!({});
    let mut required = vec!["op"];
    let mut example = json!({});
    for Field {
        key,
        mut schema,
        required: mandatory,
    } in [
        field("op", json!({"const":name,"examples":[name]})),
        field("version", json!({"const":1,"default":1,"examples":[1]})).optional("1"),
    ]
    .into_iter()
    .chain(fields)
    {
        if mandatory && key != "op" {
            required.push(key);
        }
        let value = schema["examples"][0].clone();
        annotate(key, &mut schema, &value, name);
        properties[key] = schema;
        if key != "text" || name.starts_with("comment.") {
            example[key] = value;
        }
    }
    let mut schema = json!({"$schema":"https://json-schema.org/draft/2020-12/schema",
        "title":name,"description":description,"type":"object","properties":properties,
        "required":required,"additionalProperties":false,"examples":[example]});
    if name.starts_with("notes.") && schema["properties"].get("text").is_some() {
        schema["anyOf"] = json!([{"required":["text"]},{"required":["notes"]}]);
    }
    schema
}

pub fn describe(name: Option<&str>) -> Result<Value> {
    if let Some(name) = name {
        return operation(name);
    }
    Ok(
        json!({"version":1,"operations":OPS,"batch":{"base":0,"author":"example","ops":[generate("track.create",0)?]}}),
    )
}

/// Generate a schema-shaped operation. Reference IDs are stable so callers
/// can set up one fixture regardless of the seed. Seed zero is the manual example.
pub fn generate(name: &str, seed: u64) -> Result<Value> {
    let schema = operation(name)?;
    let mut op = schema["examples"][0].clone();
    if seed != 0 {
        let mut draw = 0;
        vary(&schema, &mut op, &mut || {
            draw += 1;
            alujo_dsp::random::philox(seed as u32, 0, seed, draw)[0]
        });
    }
    Ok(op)
}

fn vary(schema: &Value, value: &mut Value, random: &mut impl FnMut() -> u32) {
    if let Some(fields) = value.as_object_mut() {
        for (key, child) in fields {
            let property = &schema["properties"][key];
            match key.as_str() {
                "seed" => *child = json!(random()),
                "numerator" => *child = json!(random() % 8 + 1),
                "at" if schema["title"] == "clip.split" => *child = json!(random() % 61439 + 1),
                "at" if schema["title"]
                    .as_str()
                    .is_some_and(|s| matches!(s, "Marker" | "Section" | "Clip" | "Note")) =>
                {
                    *child = json!(random() % 61440)
                }
                "shift" => *child = json!(random() % 15360),
                "transpose" if schema["title"] == "notes.transform" => {
                    *child = json!(i64::from(random() % 25) - 12)
                }
                "name" if schema["title"] != "preset.load" => {
                    *child = json!(format!("Example {}", random()))
                }
                "gain_db" | "bpm" | "pan" | "key" | "tonic" | "velocity" | "chance" | "root"
                | "transpose" | "value"
                    if child.is_number() && property["minimum"].is_i64() =>
                {
                    let low = property["minimum"].as_i64().unwrap();
                    let high = property["maximum"].as_i64().unwrap();
                    *child = json!(low + i64::from(random()) % (high - low + 1));
                }
                _ if child.is_boolean() && key != "cascade" => *child = json!(random() & 1 == 1),
                _ => vary(property, child, random),
            }
        }
    } else if let Some(entries) = value.as_array_mut() {
        for item in entries {
            vary(&schema["items"], item, random);
        }
    }
}

fn render_fields(out: &mut String, schema: &Value, path: &str) {
    if let Some(props) = schema["properties"].as_object() {
        for (name, field) in props {
            let full = format!("{path}{name}").replace(".[]", "[]");
            let required = schema["required"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == name));
            let default = if required {
                "required".to_string()
            } else if let Some(x) = field["x-omitted"].as_str() {
                x.to_owned()
            } else {
                field
                    .get("default")
                    .map_or("optional".into(), Value::to_string)
            };
            let range = if let Some(c) = field
                .get("const")
                .or_else(|| field.get("enum"))
                .or_else(|| field.get("pattern"))
            {
                c.to_string()
            } else if let Some(low) = field.get("minimum") {
                format!(
                    "{low}…{}",
                    field.get("maximum").map_or("∞".into(), Value::to_string)
                )
            } else if field.get("minLength").is_some() || field.get("minItems").is_some() {
                "nonempty".into()
            } else {
                "—".into()
            };
            let ty = field["type"]
                .as_str()
                .map_or_else(|| field["type"].to_string(), str::to_owned);
            let _ = writeln!(
                out,
                "| `{full}` | {} | {} | {} | {} | `{}` |",
                if ty == "null" { "constant" } else { &ty },
                field["x-unit"].as_str().unwrap_or("—"),
                range,
                default,
                field["examples"][0]
            );
            render_fields(out, field, &format!("{full}."));
        }
    }
    if let Some(item) = schema.get("items") {
        render_fields(out, item, &format!("{path}[]."));
    }
    if let Some(entry) = schema.get("additionalProperties").filter(|x| x.is_object()) {
        render_fields(out, entry, &format!("{path}*."));
    }
}

pub fn help(name: &str) -> Result<String> {
    let schema = operation(name)?;
    let mut text = format!(
        "## {name}\n\n{}\n\n| Field | Type | Unit | Range | If omitted | Example |\n|---|---|---|---|---|---|\n",
        schema["description"].as_str().unwrap()
    );
    render_fields(&mut text, &schema, "");
    let _ = writeln!(&mut text, "\n```json\n{}\n```\n", schema["examples"][0]);
    Ok(text)
}

pub fn manual() -> String {
    let mut out = String::from(
        "# Operation reference\n\nGenerated by the studio schema tests. See [using operations](phase-01-ops.md) for setup, units and regeneration.\n\n",
    );
    for op in OPS {
        out.push_str(&help(op).expect("registered operation"));
    }
    out.pop();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::edit;
    fn fixture() -> Project {
        let mut ops = json!([
            {"op":"track.create","id":"trk_a"},{"op":"track.create","id":"trk_b"},
            {"op":"content.create","id":"cnt_a","value":{"notes":{"not_a":{}}}},
            {"op":"content.create","id":"cnt_b"},
            {"op":"clip.create","id":"clp_a","value":{"track":"trk_a","content":"cnt_a"}},
            {"op":"device.insert","id":"dev_a","track":"trk_a"},
            {"op":"send.create","id":"snd_a","value":{"from":"trk_a","to":"trk_b"}},
            {"op":"comment.create","id":"cmt_a","target":{"kind":"bar","bar":1},"text":"Test"},
            {"op":"section.create","id":"sec_a"},
            {"op":"marker.create","id":"mrk_a"},
            {"op":"param.automate","id":"lan_a","value":{"target":"trk_a","points":[{}]}}
        ]);
        edit(&Project::default(), ops.as_array_mut().unwrap(), 1).unwrap()
    }

    #[test]
    fn generated_operations_apply() {
        let base = fixture();
        for &name in OPS {
            if name.starts_with("history.") {
                continue;
            }
            assert_eq!(describe(Some(name)).unwrap()["additionalProperties"], false);
            let mut p = base.clone();
            if name == "content.delete" {
                p.clips.clear();
            }
            if matches!(name, "asset.relink" | "asset.derive") {
                p.assets.insert(HASH.into(), Asset::default());
            }
            for seed in [0, 1, 2, 42, u64::MAX] {
                let op = generate(name, seed).unwrap();
                assert_eq!(generate(name, seed).unwrap(), op);
                if let Err(e) = edit(&p, &mut [op.clone()], 2) {
                    panic!("{op} failed with {e}");
                }
            }
        }
        assert_ne!(
            generate("track.create", 1).unwrap(),
            generate("track.create", 2).unwrap()
        );
    }

    #[test]
    fn payload_changes_reach_all_consumers() {
        let s = describe(Some("track.create")).unwrap();
        let docs = manual();
        let cli = help("track.create").unwrap();
        let generated = generate("track.create", 42).unwrap();
        for key in json!(Track::default()).as_object().unwrap().keys() {
            assert!(
                s["properties"]["value"]["properties"][key]
                    .get("examples")
                    .is_some()
            );
            assert!(s["examples"][0]["value"].get(key).is_some());
            assert!(generated["value"].get(key).is_some());
            assert!(cli.contains(&format!("value.{key}")));
        }
        assert!(docs.contains(&cli));
        assert_eq!(
            describe(Some("notes.update")).unwrap()["required"],
            json!(["op", "id", "note"])
        );
        assert_eq!(
            describe(Some("param.automate")).unwrap()["required"],
            json!(["op", "value"])
        );
        assert!(describe(Some("unknown")).is_err());
    }

    #[test]
    fn documented_batch_applies_to_blank_project() {
        let guide = include_str!("../../../docs/spec/phase-01-ops.md");
        let example = |heading: &str| -> Value {
            let section = guide
                .split_once(heading)
                .unwrap()
                .1
                .split("## ")
                .next()
                .unwrap();
            let text = section
                .split_once("```json")
                .unwrap()
                .1
                .split_once("```")
                .unwrap()
                .0;
            serde_json::from_str(text).unwrap()
        };
        let mut batch = example("## Apply an edit");
        let project = edit(&Project::default(), batch["ops"].as_array_mut().unwrap(), 1).unwrap();
        assert_eq!(project.clips.len(), 2);
        let phrase = example("## Repeat a musical phrase");
        let arranged = edit(&project, &mut [phrase], 2).unwrap();
        assert_eq!(arranged.clips.len(), 5);
        assert_eq!(arranged.contents.len(), 3);
        assert_eq!(arranged.end_tick(), 10 * 61440);
    }

    #[test]
    fn reference_is_current() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/spec/phase-01-ops-reference.md");
        let generated = manual();
        if std::env::var_os("ALUJO_UPDATE_OPS").is_some() {
            std::fs::write(&path, &generated).unwrap();
        }
        assert!(
            std::fs::read_to_string(path).unwrap().replace("\r\n", "\n") == generated,
            "Regenerate the manual using ALUJO_UPDATE_OPS=1"
        );
    }
}
