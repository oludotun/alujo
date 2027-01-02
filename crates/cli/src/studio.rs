use alujo_studio::{
    Error, Result,
    export::{self, Settings},
    formats, inspect,
    model::*,
    ops, song,
    store::{Store, atomic},
};
use serde_json::{Value, json};
use std::{fs, io::Read, path::Path, str::FromStr};

pub const USAGE: &str = "Alujo headless studio
  new DIR [--seed N] [--rate HZ] [--name NAME]
  apply DIR BATCH.json|- [--dry-run]     overview DIR
  query DIR COLLECTION|JSON              history DIR
  comments DIR [--open]                  apply DIR BATCH.json  (comment.*)
  undo|redo DIR [--batch REV] [--author NAME]
  branch DIR list|create|switch|discard|review|merge NAME [--resolve ours|theirs|JSON] [--base REV]
  branch DIR adopt NAME --agent GRANT_ID
  snapshot DIR list|save|recall|delete NAME [--tracks IDS] [--fields CONTROLS] [--devices IDS]
  compare DIR branch|merge|snapshot NAME [--resolve JSON]
  play DIR [--silent] [--check]
  render DIR [--range START:END] [--tracks ID,ID] [--quick] [-o FILE]
  export DIR [--master] [--stems] [--dry] [--through-master] [--verified]
             [--lufs LU] [--tp DB] [--bits 16|24|32] [--format wav|aiff|rf64|flac|midi]
  import DIR FILE [--model ID --licence NAME [--seed N] [--prompt-hash HEX] [--parents IDS]]
  provenance DIR                         analyze DIR|FILE [--production|--harmony]
  theory list | scale ROOT NAME | chord ROOT QUALITY | identify MIDI,MIDI,... | range NAME
  theory voice ROOT QUALITY INSTRUMENT [--voices N] [--bass PITCH_CLASS] [--from MIDI,MIDI,...]
  verify-c2pa FILE                       export DIR --c2pa [--verified]
  collect DIR                            check-backup DIR
  replay DIR                             verify DIR/receipt.json
  testsong [DIR] [--seed N] [--level 1..5] [--bars N] [--rate HZ]
  access DIR issue [read|suggest|branch|direct]  access DIR list
  access DIR approve|reject|revoke ID
  mcp DIR [--connect]                    ops [NAME] [--schema]
  models                                 worker-check CACHE --accept-licence ID [--seed N]
  probe                                  matrix
Options accept --json. Positions use ticks (15360 per quarter) or bar.beat.tick.";
fn bad(s: &str) -> Error {
    Error::new("E_SCHEMA", "args", s)
}
fn opt<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.windows(2).find(|v| v[0] == key).map(|v| v[1].as_str())
}
fn num<T: FromStr>(args: &[String], key: &str, default: T) -> Result<T> {
    opt(args, key).map_or(Ok(default), |v| {
        v.parse()
            .map_err(|_| bad(&format!("Invalid value for {key}")))
    })
}
fn required(args: &[String], pos: usize) -> Result<&str> {
    args.get(pos).map(String::as_str).ok_or_else(|| bad(USAGE))
}
fn batch(input: &str) -> Result<Value> {
    let mut buf = String::new();
    if input == "-" {
        std::io::stdin().read_to_string(&mut buf)?;
    } else if input.starts_with(['{', '[']) {
        buf = input.into();
    } else {
        buf = fs::read_to_string(input)?;
    }
    Ok(serde_json::from_str(&buf)?)
}
fn flags(args: &[String], start: usize) -> Result<()> {
    let mut i = start;
    while i < args.len() {
        match args[i].as_str() {
            "--harmony" if args[0] == "analyze" => (),
            "--c2pa" | "--production" | "--quick" | "--dry" | "--verified" | "--stems"
            | "--through-master" | "--master" | "--dry-run" | "--schema" => (),
            "--model" | "--licence" | "--prompt-hash" | "--parents" | "--bits" | "--format"
            | "--lufs" | "--tp" | "--tracks" | "--range" | "-o" | "--author" | "--seed"
            | "--level" | "--bars" | "--rate" | "--name" | "--batch" => {
                i += 1;
                required(args, i)?;
            }
            _ => return Err(bad(&format!("Unexpected argument {}", args[i]))),
        }
        i += 1;
    }
    Ok(())
}
fn versions(args: &[String]) -> Result<Value> {
    let mut store = Store::open(Path::new(required(args, 1)?), false)?;
    let cmd = &args[0];
    let sub = required(args, 2)?;
    if sub == "list" && cmd != "compare" && args.len() == 3 {
        return alujo_studio::versions::list(&store);
    }
    let prefix = if cmd == "snapshot" { "mixer" } else { "branch" };
    let mut options = json!({"action":format!("{prefix}.{sub}"),"base":store.revision(),"name":required(args,3)?,"kind":sub});
    let mut extra = args[4..].chunks_exact(2);
    for pair in &mut extra {
        let arg = &pair[1];
        match pair[0].as_str() {
            "--base" => {
                options["base"] = json!(arg.parse::<u64>().map_err(|_| bad("Expected revision"))?)
            }
            "--agent" => options["agent"] = json!(arg),
            "--resolve" => {
                options["choices"] = match arg.as_str() {
                    "ours" | "theirs" => json!({"*":arg}),
                    _ => serde_json::from_str(arg)?,
                }
            }
            "--tracks" | "--fields" | "--devices" if cmd == "snapshot" || sub == "snapshot" => {
                options[&pair[0][2..]] = if arg == "none" && pair[0] == "--devices" && sub == "save"
                {
                    json!([])
                } else {
                    json!(arg.split(',').collect::<Vec<_>>())
                };
            }
            _ => return Err(bad("Unknown version option")),
        }
    }
    if !extra.remainder().is_empty() {
        return Err(bad("Missing version option value"));
    }
    if cmd == "compare" {
        let (a, b) = alujo_studio::versions::pair(&store, &options)?;
        return Ok(alujo_studio::versions::compare(&store.root, &a, &b)?.report);
    }
    alujo_cli::access::owner_versions(&mut store, &options)
}
pub fn run(args: &[String]) -> Result<Value> {
    let cmd = required(args, 0)?;
    if cmd == "theory" {
        return crate::theory::run(&args[1..]);
    }
    if matches!(cmd, "branch" | "snapshot" | "compare") {
        return versions(args);
    }
    if cmd == "comments" {
        let root = Path::new(required(args, 1)?);
        if args.len() > 3 || args.get(2).is_some_and(|a| a != "--open") {
            return Err(bad("comments DIR [--open]"));
        }
        let store = Store::open(root, false)?;
        let query = if args.len() == 3 {
            json!({"select":"pins","where":{"resolved":false}})
        } else {
            json!({"select":"comments"})
        };
        return inspect::query(&store.project, &query);
    }
    if cmd == "access" {
        return alujo_cli::access::command(&args[1..]);
    }
    if cmd == "verify-c2pa" && args.len() == 2 {
        return alujo_studio::credentials::verify(Path::new(&args[1]));
    }
    if args.iter().any(|s| s == "--c2pa") && !matches!(cmd, "export" | "render") {
        return Err(bad("Use --c2pa with audio export or render"));
    }
    if cmd == "models" && args.len() == 1 {
        let model = alujo_ai::manifest();
        return Ok(json!({"models":[{"manifest":model, "id":model.id(), "fixture":true}]}));
    }
    if cmd == "worker-check" {
        return worker_check(&args[1..]);
    }
    let has = |key: &str| args.iter().any(|s| s == key);
    if cmd == "ops" {
        let mut names = args[1..].iter().filter(|x| *x != "--schema");
        let name = names.next().map(String::as_str);
        if names.next().is_some() {
            return Err(bad("Expected a single operation name"));
        }
        return ops::describe(name);
    }
    if cmd == "testsong" {
        let seed = num(args, "--seed", 0u64)?;
        let level = num(args, "--level", 3)?;
        let bars = num(args, "--bars", 8)?;
        let p = song::generate(seed, level, bars, num(args, "--rate", 48000)?)?;
        let default = format!("study-{seed}");
        let dir = args.get(1).filter(|d| !d.starts_with("--"));
        flags(args, if dir.is_some() { 2 } else { 1 })?;
        let root = Path::new(dir.unwrap_or(&default));
        let s = Store::create(root, p)?;
        let mut report = export::export(
            &s,
            &Settings {
                verified: true,
                stems: true,
                dry: true,
                bits: 32,
                ..Default::default()
            },
            None,
        )?;
        atomic(
            &root.join("answers.json"),
            &serde_json::to_vec_pretty(&song::answers(&s.project))?,
        )?;
        report["dir"] = json!(root);
        return Ok(report);
    }
    if !matches!(
        cmd,
        "new"
            | "apply"
            | "query"
            | "provenance"
            | "overview"
            | "history"
            | "undo"
            | "redo"
            | "play"
            | "render"
            | "export"
            | "import"
            | "collect"
            | "check-backup"
            | "replay"
            | "verify"
            | "analyze"
            | "mcp"
    ) {
        return Err(bad("Unknown command. Run alujo --help."));
    }
    let root = Path::new(required(args, 1)?);
    if cmd == "play" {
        if args[2..]
            .iter()
            .any(|a| !matches!(a.as_str(), "--check" | "--silent"))
        {
            return Err(bad("play DIR [--silent] [--check]"));
        }
        #[cfg(any(windows, target_os = "macos", feature = "playback"))]
        return crate::playback::play(root, has("--silent"), has("--check"));
        #[cfg(not(any(windows, target_os = "macos", feature = "playback")))]
        return Err(bad(
            "Build with --features alujo-cli/playback for device output",
        ));
    }
    flags(
        args,
        if matches!(cmd, "apply" | "query" | "import") {
            3
        } else {
            2
        },
    )?;
    if cmd == "new" {
        let seed = num(args, "--seed", 0u64)?;
        let name = opt(args, "--name").unwrap_or("Untitled").to_owned();
        let id = format!(
            "prj_{}",
            &alujo_studio::rules::digest(json!([name, seed]))[..16]
        );
        let p = Project {
            id,
            name,
            seed,
            sample_rate: num(args, "--rate", 48000)?,
            ..Default::default()
        };
        return Ok(Store::create(root, p)?.summary());
    }
    if cmd == "check-backup" {
        return Store::verify_backup(root);
    }
    if cmd == "verify" {
        return export::verify(root);
    }
    if cmd == "analyze" && has("--harmony") {
        if root.is_file() || has("--production") {
            return Err(bad("Use --harmony alone with a project directory"));
        }
        return Ok(inspect::harmony(&Store::open(root, false)?.project));
    }
    if cmd == "analyze" && root.is_file() {
        let (rate, pcm) = alujo_studio::audio::read(root)?;
        return Ok(alujo_studio::audio::analyze(
            rate,
            &pcm,
            &Default::default(),
        ));
    }
    let mut s = Store::open(root, cmd == "replay")?;
    match cmd {
        "replay" => {
            s.check_assets()?;
            Ok(s.summary())
        }
        "provenance" => Ok(json!(alujo_studio::provenance::Index::new(&s.project)?)),
        "overview" => Ok(inspect::overview(&s)),
        "collect" => s.collect_assets(),
        "query" => {
            let q = required(args, 2)?;
            let args = if q.starts_with('{') || q == "-" || q.ends_with(".json") {
                batch(q)?
            } else {
                json!(q)
            };
            inspect::query(&s.project, &args)
        }
        "history" => Ok(json!(
            s.entries
                .iter()
                .map(
                    |e| json!({"revision":e.revision,"author":e.author,"hash":e.hash,
            "undo_of":e.undo_of,"ops":e.ops.iter().map(|v|&v["op"]).collect::<Vec<_>>()})
                )
                .collect::<Vec<_>>()
        )),
        "undo" | "redo" => {
            let author = opt(args, "--author");
            let target = if has("--batch") {
                Some(num(args, "--batch", 0u64)?)
            } else {
                None
            };
            let mut edit = json!({"op":format!("history.{cmd}"),"by_author":author.is_some()});
            if let Some(rev) = target {
                edit["batch"] = json!(rev);
            }
            s.apply(
                json!({"author":author.unwrap_or("local"),"ops":[edit]}),
                has("--dry-run"),
            )
        }
        "apply" => s.apply(batch(required(args, 2)?)?, has("--dry-run")),
        "import" => {
            let mut p = s.project.clone();
            let file = Path::new(required(args, 2)?);
            let generated = opt(args, "--model");
            if generated.is_none()
                && ["--licence", "--seed", "--prompt-hash", "--parents"]
                    .iter()
                    .any(|key| has(key))
            {
                return Err(bad("Generated audio metadata requires --model"));
            }
            if let Some(model) = generated {
                if model.trim().is_empty()
                    || opt(args, "--licence").is_none_or(|s| s.trim().is_empty())
                {
                    return Err(bad("Generated audio needs a model identifier and licence"));
                }
                if opt(args, "--prompt-hash")
                    .is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err(bad("Expected a 64-digit prompt digest, never prompt text"));
                }
                if !matches!(
                    file.extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .as_str(),
                    "wav" | "wave" | "rf64" | "aif" | "aiff" | "flac" | "mp3" | "ogg"
                ) {
                    return Err(bad("Expected generated audio"));
                }
            }
            let mut report = formats::import(root, &mut p, file)?;
            if let Some(model) = generated {
                let id = report["origin"].as_str().unwrap().to_owned();
                let parents = opt(args, "--parents")
                    .map(|s| s.split(',').collect::<Vec<_>>())
                    .unwrap_or_default();
                let prior = alujo_studio::provenance::Index::new(&s.project)?;
                for key in &parents {
                    let source = prior
                        .origins
                        .get(*key)
                        .ok_or_else(|| bad("Unknown input origin"))?;
                    p.origins
                        .entry(key.to_string())
                        .or_insert_with(|| source.clone());
                }
                let origin = p.origins.get_mut(&id).unwrap();
                origin["kind"] = json!("generated");
                origin["author"] = json!("owner declaration");
                origin["model"] = json!(model);
                origin["licence"] = json!(opt(args, "--licence"));
                origin["parents"] = json!(parents);
                origin["contains_original_recording"] = json!(
                    parents
                        .iter()
                        .any(|key| prior.origins[*key]["contains_original_recording"] == true)
                );
                if has("--seed") {
                    origin["seed"] = json!(num(args, "--seed", 0u64)?);
                }
                if let Some(prompt) = opt(args, "--prompt-hash") {
                    origin["prompt"] = json!(prompt);
                }
                report["generated"] = json!(true);
                alujo_studio::provenance::Index::new(&p)?;
            }
            let update = s.imported(p, report.clone())?;
            Ok(
                json!({"revision":update["revision"],"project_hash":update["project_hash"],"report":report}),
            )
        }
        "render" | "export" => {
            let output = opt(args, "-o").map(Path::new);
            let format = opt(args, "--format")
                .or_else(|| output?.extension()?.to_str())
                .unwrap_or("wav")
                .to_ascii_lowercase();
            if let Some(path) = output {
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if path.is_symlink()
                    || (format != ext
                        && !matches!(
                            (format.as_str(), ext.as_str()),
                            ("midi", "mid") | ("aiff", "aif")
                        ))
                {
                    return Err(bad(
                        "Use a regular output file with an extension matching the format",
                    ));
                }
            }
            if matches!(format.as_str(), "mid" | "midi") {
                if has("--verified") || has("--c2pa") {
                    return Err(bad("PCM verification requires an audio format"));
                }
                if has("--tracks") || has("--range") {
                    return Err(bad(
                        "MIDI export writes the whole project. Use an audio format for track or range selection.",
                    ));
                }
                let path = output
                    .map(Path::to_owned)
                    .unwrap_or_else(|| root.join("song.mid"));
                formats::midi(&s.project, &path)?;
                return Ok(json!({"file":path}));
            }
            let range = if let Some(v) = opt(args, "--range") {
                let (a, b) = v.split_once(':').ok_or_else(|| bad("Expected START:END"))?;
                Some([export::tick(&s.project, a)?, export::tick(&s.project, b)?])
            } else {
                None
            };
            let settings = Settings {
                format: format.clone(),
                bits: num(
                    args,
                    "--bits",
                    if cmd == "render" && matches!(format.as_str(), "wav" | "rf64") {
                        32
                    } else {
                        24
                    },
                )?,
                stems: has("--stems"),
                dry: has("--dry"),
                through_master: has("--through-master"),
                c2pa: has("--c2pa"),
                verified: has("--verified"),
                quick: has("--quick"),
                lufs: if has("--lufs") {
                    Some(num(args, "--lufs", -14.)?)
                } else {
                    None
                },
                tp: num(args, "--tp", -1.)?,
                range,
                tracks: opt(args, "--tracks")
                    .map(|v| v.split(',').map(str::to_string).collect())
                    .unwrap_or_default(),
            };
            export::export(&s, &settings, output)
        }
        "analyze" if has("--production") => alujo_studio::production::audit(&s.project, root),
        "analyze" => export::analyze(&s),
        _ => Err(bad(USAGE)),
    }
}

fn worker_check(args: &[String]) -> Result<Value> {
    use alujo_ai::{Queue, Request, State};
    let (root, accepted, seed) = match args {
        [root, flag, accepted] if flag == "--accept-licence" => (root, accepted, 0),
        [root, flag, accepted, option, seed]
            if flag == "--accept-licence" && option == "--seed" =>
        {
            (
                root,
                accepted,
                seed.parse().map_err(|_| bad("Expected an unsigned seed"))?,
            )
        }
        _ => {
            return Err(bad(
                "Run alujo models, then worker-check CACHE --accept-licence ID [--seed N]",
            ));
        }
    };
    let queue = Queue::new(root.into())?;
    let ticket = queue.submit(Request::example(seed), accepted)?;
    loop {
        match ticket.state() {
            state @ State::Complete { .. } => {
                return Ok(json!({"key":ticket.key(),"result":state}));
            }
            State::Failed { code, message } => return Err(Error::new(&code, "worker", message)),
            State::Cancelled => return Err(Error::new("E_CANCELLED", "worker", "Cancelled")),
            _ => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
}

#[test]
fn rejects_partial_midi_before_writing() {
    let dir = std::env::temp_dir().join(format!("alujo-partial-midi-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    drop(Store::create(&dir, Project::default()).unwrap());
    for (flag, value) in [("--tracks", "trk_a"), ("--range", "1:4")] {
        let args = [
            "export",
            dir.to_str().unwrap(),
            "--format",
            "midi",
            flag,
            value,
        ]
        .map(str::to_owned);
        assert!(run(&args).unwrap_err().message.contains("whole project"));
        assert!(!dir.join("song.mid").exists());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
