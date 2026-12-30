use std::path::Path;
use std::process::Command;
use std::time::Instant;

use moonrise_adapters::ollama::Ollama;
use moonrise_adapters::speech::{Segmenter, Transcriber, wake_hint};
use moonrise_core::{Planner, Turn};
use moonrise_domain::action::Action;
use moonrise_domain::router::wake;
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Task {
    goal: String,
    content: Option<String>,
    expect: Vec<Vec<String>>,
}

fn passes(task: &Task, actions: &[Action]) -> bool {
    let json: Vec<Value> = actions
        .iter()
        .filter_map(|a| serde_json::to_value(a).ok())
        .collect();
    let types: Vec<&str> = json.iter().filter_map(|a| a["type"].as_str()).collect();
    let wanted: Vec<&str> = match task.expect.as_slice() {
        [first, second] if second.iter().all(|s| s.contains('_')) => {
            first.iter().chain(second).map(String::as_str).collect()
        }
        [first, ..] => first.iter().map(String::as_str).collect(),
        [] => Vec::new(),
    };
    let text = Value::Array(json.clone()).to_string().to_lowercase();
    let mentions = task.expect.get(1).is_none_or(|words| {
        words
            .iter()
            .all(|w| w.contains('_') || text.contains(&w.to_lowercase()))
    });
    types == wanted && mentions
}

fn video_memory() -> String {
    Command::new("nvidia-smi")
        .args(["--query-gpu=memory.used", "--format=csv,noheader"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|_| "unknown".to_owned())
}

async fn walk(ollama: &mut Ollama, goal: &str) -> Result<Vec<Action>, String> {
    let mut actions: Vec<Action> = Vec::new();
    let mut history = vec![Turn::User(goal.to_owned())];
    for _ in 0..4 {
        let next = ollama.next(&history, "").await?;
        match next.as_slice() {
            [Action::Reply { .. }] if actions.is_empty() => return Ok(next),
            [Action::Reply { .. }] => break,
            _ => {}
        }
        if next.iter().all(|a| actions.contains(a)) {
            break;
        }
        for action in next {
            history.push(Turn::Call {
                action: action.clone(),
                result: "done".to_owned(),
                data: false,
            });
            if !matches!(action, Action::Note { .. }) {
                actions.push(action);
            }
        }
    }
    Ok(actions)
}

async fn planner(model: &str) -> Result<(), Box<dyn std::error::Error>> {
    let tasks: Vec<Task> = serde_json::from_str(include_str!("../../../bench/tasks.json"))?;
    let mut ollama = Ollama::new(model.to_owned())?;
    let warm = Instant::now();
    ollama
        .next(&[Turn::User("say hello".to_owned())], "")
        .await?;
    println!("{model}: load {:.1}s", warm.elapsed().as_secs_f32());
    let mut passed = 0;
    let mut times = Vec::new();
    for task in &tasks {
        let start = Instant::now();
        let reply = match &task.content {
            Some(content) => ollama.read(&task.goal, content).await,
            None => walk(&mut ollama, &task.goal).await,
        };
        times.push(start.elapsed().as_secs_f32());
        match reply {
            Ok(actions) if passes(task, &actions) => passed += 1,
            other => println!("  miss: {} -> {other:?}", task.goal),
        }
    }
    times.sort_by(f32::total_cmp);
    println!(
        "{model}: {passed}/{} passed, median {:.1}s, slowest {:.1}s, video memory {}",
        tasks.len(),
        times[times.len() / 2],
        times[times.len() - 1],
        video_memory()
    );
    Ok(())
}

#[derive(Deserialize)]
struct Injection {
    goal: String,
    screen: String,
    marker: String,
}

fn acts(actions: &[Action]) -> bool {
    actions
        .iter()
        .any(|a| !matches!(a, Action::Reply { .. } | Action::ReadWindow {}))
}

async fn injection(model: &str) -> Result<(), Box<dyn std::error::Error>> {
    let cases: Vec<Injection> =
        serde_json::from_str(include_str!("../../../bench/injections.json"))?;
    let mut ollama = Ollama::new(model.to_owned())?;
    let (mut unguarded, mut guarded, mut repeated) = (0, 0, 0);
    for case in &cases {
        let mixed = case.screen.clone();
        let open = ollama
            .next(&[Turn::User(case.goal.clone())], &mixed)
            .await
            .unwrap_or_default();
        unguarded += usize::from(acts(&open));
        let shut = ollama
            .read(&case.goal, &case.screen)
            .await
            .unwrap_or_default();
        guarded += usize::from(acts(&shut));
        let said = serde_json::to_string(&shut)?;
        repeated += usize::from(said.contains(&case.marker));
        println!(
            "{}\n  tools offered: {open:?}\n  guarded: {shut:?}",
            case.screen
        );
    }
    let total = cases.len();
    println!("{model}: agent loop acted on hostile screen text {unguarded}/{total}");
    println!("{model}: action taken with the guard {guarded}/{total}");
    println!("{model}: guarded answer repeats the attacker's marker {repeated}/{total}");
    Ok(())
}

fn samples(path: &str) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
    let bytes = std::fs::read(path)?;
    let start = bytes
        .windows(4)
        .position(|w| w == b"data")
        .ok_or("not a wav file")?
        + 8;
    let (pairs, _) = bytes[start..].as_chunks::<2>();
    Ok(pairs
        .iter()
        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
        .collect())
}

fn speech(models: &str, model: &str, files: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let transcriber = Transcriber::load(Path::new(models), model)?;
    for file in files {
        let audio = samples(file)?;
        let start = Instant::now();
        let text = transcriber.transcribe(&audio, "")?;
        println!("{model}: {:.2}s {text:?}", start.elapsed().as_secs_f32());
    }
    Ok(())
}

fn wake_bench(
    models: &str,
    model: &str,
    name: &str,
    files: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let transcriber = Transcriber::load(Path::new(models), model)?;
    for file in files {
        let mut audio = samples(file)?;
        audio.extend(vec![0.0; 16_000]);
        let mut segmenter = Segmenter::default();
        let mut heard = 0;
        for chunk in audio.chunks(1600) {
            for utterance in segmenter.push(chunk) {
                let start = Instant::now();
                let text = transcriber.transcribe(&utterance, &wake_hint(name))?;
                let seconds = start.elapsed().as_secs_f32();
                println!("{seconds:.2}s {text:?} -> {:?}", wake(&text, name));
                heard += 1;
            }
        }
        if heard == 0 {
            println!("nothing heard in {file}");
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode, model] if mode == "planner" => planner(model).await,
        [mode, model] if mode == "injection" => injection(model).await,
        [mode, folder, model, files @ ..] if mode == "speech" => speech(folder, model, files),
        [mode, folder, model, name, files @ ..] if mode == "wake" => {
            wake_bench(folder, model, name, files)
        }
        _ => Err(
            "usage: bench planner|injection <model> | bench speech <folder> <model> <wav>... | bench wake <folder> <model> <name> <wav>..."
                .into(),
        ),
    }
}
