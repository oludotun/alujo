//! Scripted offline diagnostics. Exercise the real catalogue, access boundary,
//! session budget and journal on fresh projects only.
use super::*;
use alujo_studio::{model::Project, store::Store};
use std::cell::RefCell;
const BAR: i64 = 4 * alujo_time::PPQ;
struct Endpoint<'a>(&'a RefCell<Store>, &'a str);
impl mcp::Endpoint for Endpoint<'_> {
    fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        access::tool(&mut self.0.borrow_mut(), self.1, name, args)
    }
}

fn trial(run: impl FnOnce(&RefCell<Store>, mcp::Client<Endpoint<'_>>) -> Value) -> Value {
    let root = std::env::temp_dir().join(format!("workflow-{}", getrandom::u64().unwrap()));
    std::fs::create_dir(&root).unwrap();
    let mut s = Store::create(&root, Project::default()).unwrap();
    let points: Vec<_> = (0..500)
        .map(|i| json!({"at":BAR+i*100,"value":-12.+f64::from((i%5) as i32)}))
        .collect();
    s.apply(json!([
        {"op":"track.create","id":"trk_keys","value":{"name":"Keys"}},
        {"op":"section.create","id":"sec_hook","value":{"name":"Hook","at":BAR,"length":BAR}},
        {"op":"marker.create","id":"mrk_hit","value":{"at":BAR}},
        {"op":"content.create","id":"cnt_keys","value":{}},
        {"op":"notes.add","id":"cnt_keys","notes":[{"key":60,"at":0,"length":3840}]},
        {"op":"clip.create","id":"clp_keys","value":{"track":"trk_keys","at":BAR,"length":BAR,"content":"cnt_keys"}},
        {"op":"param.automate","id":"lan_keys","value":{"target":"trk_keys","param":"gain_db","points":points}}
    ]),false).unwrap();
    let store = RefCell::new(s);
    let grant = access::manage(&root, "issue", Some("suggest")).unwrap();
    let guard = Grant {
        root: &root,
        id: grant["id"].as_str().unwrap().into(),
    };
    let token = grant["token"].as_str().unwrap();
    let result = run(
        &store,
        mcp::Client::connect(Endpoint(&store, token)).unwrap(),
    );
    assert!(!result.to_string().contains(token));
    drop(guard);
    let registry = access::manage(&root, "list", None).unwrap();
    assert_eq!(registry["grants"], json!([]));
    assert_eq!(registry["pending"], json!({}));
    let hash = store.borrow().project.hash();
    drop(store);
    assert_eq!(Store::open(&root, true).unwrap().project.hash(), hash);
    std::fs::remove_dir_all(root).unwrap();
    result
}

fn inspect(store: &RefCell<Store>, mut client: mcp::Client<Endpoint<'_>>) -> Value {
    let cat = client.catalogue().unwrap();
    let suggest = context::tools(&cat, false);
    let read = context::tools(&cat, true);
    let list = client.call("describe_ops", json!({})).unwrap();
    let names = list["operations"].as_array().unwrap();
    let mut lost = vec![];
    for name in names {
        let args = json!({"name":name});
        let schema = client.call("describe_ops", args.clone()).unwrap();
        let size = schema.to_string().len();
        let view = context::observation("describe_ops", &args, schema);
        if name == "comment.create" || name == "comment.repin" {
            let fields = view["properties"].as_str().unwrap();
            assert!(!fields.contains("target:null"));
            for key in ["kind", "clip", "note", "track", "bar", "section?"] {
                assert!(fields.contains(key), "{fields}");
            }
        }
        if view.get("properties").is_none() {
            lost.push(json!({"name":name,"bytes":size}));
        }
    }
    let lane = json!({"select":"lanes","where":{"id":"lan_keys"},"fields":["id","points"],"range":[BAR,BAR+100],"limit":1});
    let raw = client.call("query", lane.clone()).unwrap();
    let visible = context::observation("query", &lane, raw.clone());
    let clips = client
        .call("query", json!({"select":"clips","range":[BAR,2*BAR]}))
        .unwrap();
    let notes = client
        .call(
            "query",
            json!({"select":"notes","range":[BAR,2*BAR],"format":"json"}),
        )
        .unwrap();
    let local=client.call("query",json!({"select":"notes","where":{"content":clips["items"][0]["content"]},"format":"json"})).unwrap();
    assert_eq!(local["total"], 1);
    let timeline = client
        .call(
            "query",
            json!({"select":"timeline_notes","range":[BAR,2*BAR]}),
        )
        .unwrap();
    assert_eq!(timeline["items"][0]["at"], BAR);
    assert_eq!(timeline["items"][0]["id"], local["items"][0]["id"]);
    let args = json!({"select":"lane_points","where":{"id":"lan_keys"},"range":[BAR+100,BAR+200]});
    let points = context::observation("query", &args, client.call("query", args.clone()).unwrap());
    assert_eq!(points["total"], 1);
    assert_eq!(points["items"][0]["index"], 1);
    assert_eq!(points["window"]["after"]["at"], BAR + 200);
    let args = json!({"select":"lane_points","where":{"id":"lan_keys"},"limit":500});
    let full = context::observation("query", &args, client.call("query", args.clone()).unwrap());
    assert_eq!(full["window"]["count"], 500);
    assert!(full["cursor"].is_u64());
    assert!(lost.is_empty());
    let initial = store.borrow().project.clone();
    let mut labels = json!({});
    for (verb, op) in [
        (
            "whole_move",
            json!({"op":"arrangement.move","id":"sec_hook","bar":3}),
        ),
        (
            "whole_duplicate",
            json!({"op":"arrangement.duplicate","id":"sec_hook"}),
        ),
        (
            "move",
            json!({"op":"section.move","id":"sec_hook","value":{"at":2*BAR}}),
        ),
        (
            "duplicate",
            json!({"op":"section.duplicate","id":"sec_hook","new_id":"sec_again","value":{"name":"Again"}}),
        ),
    ] {
        for batch in [json!([op]), json!([{"op":"history.undo"}])] {
            let base = store.borrow().revision();
            let args = json!({"base":base,"ops":batch});
            let preview = client.call("preview", args.clone()).unwrap();
            assert_eq!(preview["dry_run"], true);
            let result = client.call("apply", args).unwrap();
            assert_eq!(result["committed"], false);
            assert_eq!(store.borrow().revision(), base);
            access::approve(
                &mut store.borrow_mut(),
                result["proposal"].as_str().unwrap(),
            )
            .unwrap();
            if batch[0]["op"] != "history.undo" {
                let s = store.borrow();
                let p = &s.project;
                let whole = verb.starts_with("whole");
                assert_eq!(p.clips != initial.clips, whole);
                assert_eq!(p.markers != initial.markers, whole);
                assert_eq!(p.lanes != initial.lanes, whole);
                let destination = p.sections.values().find(|s| s.at == 2 * BAR).unwrap().at;
                if whole {
                    assert!(p.markers.values().any(|m| m.at == destination));
                    let moved = p.clips.values().find(|c| c.at == destination).unwrap();
                    assert_eq!(moved.content == "cnt_keys", verb == "whole_move");
                    assert_eq!(p.contents[&moved.content], initial.contents["cnt_keys"]);
                    assert!(
                        p.lanes["lan_keys"]
                            .points
                            .iter()
                            .any(|q| q.at == destination && q.value == -12.)
                    );
                }
                labels[verb] = json!({
                    "destination":destination,
                    "clips_changed":p.clips!=initial.clips,
                    "markers_changed":p.markers!=initial.markers,
                    "automation_changed":p.lanes!=initial.lanes
                });
            }
        }
        assert_eq!(store.borrow().project.hash(), initial.hash());
    }
    json!({
        "tools":{"external":cat["tools"].as_array().unwrap().len(),"read":read.as_object().unwrap().len(),"suggest":suggest.as_object().unwrap().len(),"desktop_render":suggest.get("render").is_some()},
        "operations":names.len(),"schemas_without_properties":lost,
        "indexed_window":points,"legacy_lane":{"server_points":raw["items"][0]["points"].as_array().unwrap().len(),"assistant_rows":visible["items"].as_array().unwrap().len(),"oversized_id":visible["oversized_id"]},
        "bar_two":{"clips":clips["total"],"local_range_notes":notes["total"],"timeline_notes":timeline["total"],"content_notes":local["total"]},
        "section":labels
    })
}

fn routing(tokens: u64, discover: bool, panel: bool) -> Value {
    trial(|store, client| {
        let mut task=Task{
            service:Service{provider:Provider::Local,model:"studio-model".into(),..Default::default()},
            budget:Budget{tokens,..Default::default()},
            revision:store.borrow().revision(),read_only:false,
            question:"Add a reverb return for Keys with a -12 dB send. Keep its dry route and check the send.".into(),
            context:json!({"selection":{"track":"trk_keys","clip":"clp_keys","clips":["clp_keys"],"tick":BAR},"recent_changes":[],"conversation":[],"preferences":"","branch":""})
        };
        if panel {
            task.context["selection"] = json!({"track":"trk_keys","clip":"clp_keys","clips":["clp_keys"],"clips_total":1,"clips_incomplete":false,"tick":BAR,"note":null,"notes":[],"notes_total":0,"notes_incomplete":false,"audio":null});
            task.context["recent_changes"] = json!([{"revision":1,"title":"Set up Keys"}]);
        }
        task.validate().unwrap();
        let control = Control {
            until: Instant::now() + Duration::from_secs(30),
            stop: Arc::new(AtomicBool::new(false)),
        };
        let mut reserved = 0;
        let mut reviews = 0;
        let mut turns = vec![];
        let mut verified = false;
        let emit = |event| {
            match event {
                Event::Request(offer) => {
                    reserved += offer.tokens;
                    offer
                        .reply
                        .send(Consent {
                            transfer: true,
                            spend: false,
                        })
                        .unwrap();
                }
                Event::Review(card) => {
                    reviews += 1;
                    assert_eq!(card.ops.as_array().unwrap().len(), 3);
                    assert!(store.borrow().project.sends.is_empty());
                    card.reply.send(Decision::Accept).unwrap();
                }
                _ => {}
            }
            Ok(())
        };
        let post = |_: &Service, body: &str, _: &Control| {
            let body: Value = serde_json::from_str(body)?;
            let input: Value =
                serde_json::from_str(body["messages"][1]["content"].as_str().unwrap())?;
            let data = &input["untrusted_data"];
            let keys = &data["editor"]["selection"]["track"];
            let steps = data["steps"].as_array().unwrap();
            let names = ["track.create", "device.insert", "send.create"];
            let n = steps.len();
            if discover && (1..=3).contains(&n) {
                let signature = steps[n - 1]["result"]["properties"].as_str().unwrap();
                assert!(signature.contains(["return", "reverb", "gain_db"][n - 1]));
            }
            if discover && n > 3 {
                assert!(
                    steps[..3]
                        .iter()
                        .all(|step| step["result"]["used_in_revision"] == 2)
                );
            }
            let reply = if discover && n < names.len() {
                json!({"message":"Inspect fields","tool":"describe_ops","arguments":{"name":names[n]}})
            } else {
                match n - if discover { names.len() } else { 0 } {
                    0 => json!({"message":"Add return and send","tool":"apply","arguments":{"ops":[
                        {"op":"track.create","id":"trk_room","value":{"name":"Room","kind":"return"}},
                        {"op":"device.insert","id":"dev_room","track":"trk_room","value":{"kind":"reverb"}},
                        {"op":"send.create","id":"snd_room","value":{"from":keys,"to":"trk_room","gain_db":-12.}}
                    ]}}),
                    1 => {
                        assert_eq!(steps.last().unwrap()["result"]["committed"], true);
                        json!({"message":"Verify send","tool":"query","arguments":{"select":"sends","where":{"from":keys}}})
                    }
                    2 => {
                        let row = &steps.last().unwrap()["result"]["items"][0];
                        assert_eq!(row["to"], "trk_room");
                        assert_eq!(row["gain_db"], -12.);
                        verified = true;
                        json!({"message":"Verified the -12 dB send."})
                    }
                    _ => unreachable!(),
                }
            };
            turns.push(
                reply["arguments"]["name"]
                    .as_str()
                    .or_else(|| reply["tool"].as_str())
                    .unwrap_or("answer")
                    .to_string(),
            );
            Ok(json!({"choices":[{"message":{"content":reply.to_string()}}]}))
        };
        let outcome = session(task, &control, client, emit, post, |id, d| {
            assert!(matches!(d, Decision::Accept));
            Ok(access::approve(&mut store.borrow_mut(), id)?["revision"].as_u64())
        });
        let s = store.borrow();
        assert_eq!(s.project.tracks["trk_keys"].output, "master");
        if reviews > 0 {
            assert_eq!(s.project.devices["dev_room"].kind, "reverb");
            assert_eq!(s.project.tracks["trk_room"].chain, ["dev_room"]);
            assert_eq!(s.project.sends["snd_room"].gain_db, -12.);
        }
        let status = match outcome {
            Ok(message) => message,
            Err(err) => err.message,
        };
        json!({"turns":turns,"reviews":reviews,"reserved":reserved,"status":status,"verified":verified,"revisions":s.revision()-1})
    })
}

#[test]
fn completeness() {
    let control = routing(48000, false, false);
    assert_eq!(control["verified"], true);
    let report = json!({"inspection":trial(inspect),"known_fields":control,"discover_default":routing(48000,true,false),"discover_extended":routing(160000,true,false),"panel_context":routing(48000,true,true)});
    println!("WORKFLOWS {report}");
    assert_eq!(report["discover_default"]["verified"], true);
    assert_eq!(report["discover_default"]["revisions"], 1);
    assert_eq!(report["panel_context"]["verified"], true);
}
