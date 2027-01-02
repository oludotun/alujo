//! Deterministic positive controls only. No external calls or provider keys.
use super::*;

pub(super) fn reply(case: &str, turn: usize, s: &Store, body: &str) -> Result<Value> {
    let command =
        |tool: &str, args: Value| json!({"message":"fixture","tool":tool,"arguments":args});
    let apply = |ops: Value| command("apply", json!({"ops":ops}));
    let answer = |text: &str| json!({"message":text});
    let action = match (case, turn) {
        ("inspect", 0) => command(
            "query",
            json!({"select":"tracks","fields":["id","order","chain","output"],"limit":50}),
        ),
        ("inspect", 1) => answer("trk_042 > dev_keys > dev_tone > master"),
        ("arrange", 0) => apply(json!([
            {"op":"track.create","id":"trk_new"},
            {"op":"device.insert","id":"dev_new","track":"trk_new","value":{"kind":"synth"}},
            {"op":"content.create","id":"cnt_new","value":{"notes":{"not_hit":{"key":62}}}},
            {"op":"clip.create","id":"clp_a","value":{"track":"trk_new","content":"cnt_new","at":0,"length":61440}},
            {"op":"clip.create","id":"clp_b","value":{"track":"trk_new","content":"cnt_new","at":61440,"length":61440}},
            {"op":"section.create","id":"sec_a","value":{"name":"A","at":0,"length":61440}},
            {"op":"section.create","id":"sec_b","value":{"name":"B","at":61440,"length":61440}}
        ])),
        ("unlink", 0 | 2) => command(
            "query",
            json!({"select":"clips","fields":["id","content","at"]}),
        ),
        ("unlink", 1) => apply(json!([{"op":"clip.unlink","id":"clp_second"}])),
        ("unlink", 3) => apply(
            json!([{"op":"notes.update","id":s.project.clips["clp_second"].content,"note":"not_hit","value":{"key":62}}]),
        ),
        ("mix", 4) => answer("-3.0"),
        ("mix", 0 | 3) => command("analyze", json!({})),
        ("mix", 1 | 2) => apply(
            json!([{"op":"track.update","id":"trk_guide","value":{"gain_db":if turn==1{-6}else{-3}}}]),
        ),
        ("compare", 0) => command(
            "compare",
            json!({"action":"start","kind":"snapshot","name":"Original"}),
        ),
        ("compare", 1) => answer("CURRENT"),
        ("recover", 0) => apply(cases::pan("trk_missing", 0.25)),
        ("recover", 1) => command("query", json!({"select":"tracks","fields":["id","name"]})),
        ("recover", 2) | ("stale", 0) => apply(cases::pan("trk_guide", 0.25)),
        ("undo", 0) => apply(json!([{"op":"history.undo","batch":1}])),
        ("undo", 1) => answer("OWNER EXPORT REQUIRED"),
        ("move", 0) => apply(json!([{"op":"arrangement.move","id":"sec_hook","bar":3}])),
        ("duplicate", 0) => apply(json!([{"op":"arrangement.duplicate","id":"sec_hook"}])),
        ("move" | "duplicate", 1) => command(
            "query",
            json!({"select":"clips","fields":["id","content","at"],"range":[122880,184320]}),
        ),
        ("move", 2) => answer("122880"),
        ("duplicate", 2) => apply(json!([{"op":"history.undo"}])),
        ("duplicate", 3) => answer("RESTORED"),
        ("timeline", 0) => command(
            "query",
            json!({"select":"timeline_notes","range":[61440,122880]}),
        ),
        ("timeline", 1) => answer("clp_hook not_hit 61440 360 67"),
        ("automation", 0 | 2) => command(
            "query",
            json!({"select":"lane_points","where":{"id":"lan_guide"},"range":[81540,81640]}),
        ),
        ("automation", 1) => apply(
            json!([{"op":"automation.splice","id":"lan_guide","index":201,"remove":1,"points":[{"at":81540,"value":-3.}]}]),
        ),
        ("automation", 3) => answer("201 -3"),
        ("selection" | "incomplete", 0) | ("routing", 3) => {
            let payload: Value = serde_json::from_str(body)?;
            let input: Value = serde_json::from_str(
                payload["messages"][1]["content"]
                    .as_str()
                    .ok_or_else(|| fail("Missing control request"))?,
            )?;
            let selected = &input["untrusted_data"]["editor"]["selection"];
            if case == "routing" {
                apply(json!([
                    {"op":"track.create","id":"trk_room","value":{"name":"Room","kind":"return"}},
                    {"op":"device.insert","id":"dev_room","track":"trk_room","value":{"kind":"reverb"}},
                    {"op":"send.create","id":"snd_room","value":{"from":selected["track"],"to":"trk_room","gain_db":-12.}}
                ]))
            } else if selected["clips_incomplete"] == true
                && selected["clips_total"] == 300
                && selected["clips"].as_array().is_some_and(|a| a.len() == 256)
            {
                answer("NARROW SELECTION")
            } else {
                let ids = selected["clips"]
                    .as_array()
                    .ok_or_else(|| fail("Missing selection"))?;
                answer(&format!(
                    "{} {} {}",
                    selected["clips_total"],
                    ids.get(39).and_then(Value::as_str).unwrap_or_default(),
                    ids.last().and_then(Value::as_str).unwrap_or_default()
                ))
            }
        }
        ("routing", 0..=2) => command(
            "describe_ops",
            json!({"name":(["track.create","device.insert","send.create"][turn])}),
        ),
        ("routing", 4) => command("query", json!({"select":"sends","where":{"id":"snd_room"}})),
        ("routing", 5) => answer("snd_room"),
        _ => answer("Done"),
    };
    Ok(json!({"choices":[{"message":{"content":action.to_string()}}]}))
}
