//! Deterministic positive controls only. No external calls or provider keys.
use super::*;

pub(super) fn reply(case: &str, turn: usize, s: &Store) -> Result<Value> {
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
        _ => answer("Done"),
    };
    Ok(json!({"choices":[{"message":{"content":action.to_string()}}]}))
}
