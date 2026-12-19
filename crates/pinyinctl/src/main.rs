//! `pinyinctl`: companion tool for the Rust Pinyin IME.
//!
//! Everything that needs the network or heavy work runs here rather than inside
//! the IME (which is loaded into every app): building dictionaries, online phrase
//! updates and Google Drive sync. The installer schedules `pinyinctl maintain`
//! to run regularly.

mod reading;

use pinyin_core::lexicon::{write_sys_dict, SysDict};
use pinyin_core::syllable::{format_key, parse_key, split_compact};
use pinyin_core::update::{install_online_layer, load_sources, parse_source};
use pinyin_core::userdict::{now_unix, parse_word_list, read_text_any, Op, UserData, UserEntry, UserStore};
use pinyin_core::{default_dirs, Engine, Key, Modifiers, Session};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
pinyinctl - Rust Pinyin IME companion

USAGE:
  pinyinctl info                         Show folders and dictionary sizes
  pinyinctl try [pinyin...]              Convert pinyin (interactive when no input)
  pinyinctl add <word> [pinyin]          Add a custom word, e.g. add 張三豐 (pinyin worked out)
  pinyinctl pinyin <word>...             Show the pinyin the IME would use for words
  pinyinctl forget <word> <pinyin>       Remove a learned word or hide a word
  pinyinctl export <file>                Export your dictionary (UTF-8 TSV)
  pinyinctl import <file> [--replace]    Import a word list (this IME's TSV, Rime,
                                         Google/Sogou/QQ text exports)
  pinyinctl update [--force]             Download new popular phrases (sources.txt)
  pinyinctl drive sign-in|sign-out       Connect or disconnect Google Drive
  pinyinctl drive folder [auto|<path>|off]
                                         Sync through a Google Drive for desktop folder
                                         instead (no sign-in setup); auto finds My Drive
  pinyinctl drive sync                   Two-way sync your dictionary with Drive
  pinyinctl drive backup                 Upload a dated backup to Drive
  pinyinctl drive list                   List backups in Drive
  pinyinctl drive restore [name] [--replace]
                                         Merge (or replace with) a Drive backup
  pinyinctl maintain                     Scheduled job: compact, update weekly, sync
  pinyinctl schedule install|remove      Add or remove the scheduled task (sign-in + every 2 h)
  pinyinctl enable [simplified]          Add Rust Pinyin to your Windows keyboards
                                         (under Chinese Traditional; or Simplified PRC)
  pinyinctl disable                      Remove it from your keyboards
  pinyinctl set <key> <value>            Change a setting, e.g. set script simplified
                                         (script, switch_key, page_size, full_width_punct,
                                         start_in_english, fuzzy e.g. z-zh,n-l)
  pinyinctl build-s2t <out> <STPhrases> <STCharacters> <TWVariants> <HKVariants>
                                         Build Traditional tables from OpenCC files
  pinyinctl build-dict <out.pyd> <lists...>
                                         Build a system dictionary from word lists

Folders: system dictionary in PINYIN_SYS_DIR (default %ProgramFiles%\\RustPinyin\\data),
user data in PINYIN_USER_DIR (default %APPDATA%\\RustPinyin).
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

type R = Result<(), String>;

fn run(args: &[String]) -> R {
    let (sys_dir, user_dir) = default_dirs();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        [] | ["help"] | ["--help"] | ["-h"] => {
            print!("{USAGE}");
            Ok(())
        }
        ["info"] => info(&sys_dir, &user_dir),
        ["try", rest @ ..] => try_convert(&sys_dir, &user_dir, rest),
        ["pinyin", words @ ..] if !words.is_empty() => {
            let e = Engine::load(&sys_dir, &user_dir);
            for w in words {
                println!("{w}\t{}", reading::guess(&e, w).unwrap_or_else(|| "?".into()));
            }
            Ok(())
        }
        ["add", word, py @ ..] => {
            let mut e = Engine::load(&sys_dir, &user_dir);
            let py = if py.is_empty() {
                let g = reading::guess(&e, word).ok_or_else(|| format!("cannot tell the pinyin of {word}; add it, e.g. pinyinctl add {word} ni hao"))?;
                println!("Pinyin: {g}");
                g
            } else {
                py.join(" ")
            };
            e.add_custom(word, &py)?;
            e.user.compact().map_err(|e| e.to_string())?;
            println!("Added {word}");
            Ok(())
        }
        ["forget", word, py @ ..] if !py.is_empty() => {
            let key = parse_key(&py.join(" ")).or_else(|| split_compact(&py.join(""))).ok_or("invalid pinyin")?;
            let mut s = UserStore::open(&user_dir);
            s.record(Op::Delete, word, &key);
            s.compact().map_err(|e| e.to_string())?;
            println!("{word} ({}) will no longer be offered", format_key(&key));
            Ok(())
        }
        ["export", file] => {
            let mut s = UserStore::open(&user_dir);
            s.compact().map_err(|e| e.to_string())?;
            std::fs::write(file, s.data().to_tsv()).map_err(|e| e.to_string())?;
            println!("Exported {} words to {file}", s.data().active().count());
            Ok(())
        }
        ["import", file, flags @ ..] => import(&sys_dir, &user_dir, Path::new(file), flags.contains(&"--replace")),
        ["update", flags @ ..] => update(&sys_dir, &user_dir, flags.contains(&"--force")),
        ["drive", cmd @ ..] => drive(&user_dir, cmd),
        ["maintain"] => maintain(&sys_dir, &user_dir),
        ["schedule", "install"] => schedule(true),
        ["schedule", "remove"] => schedule(false),
        ["enable"] => keyboard_list(true, TIP_TW),
        ["enable", "simplified"] => keyboard_list(true, TIP_CN),
        ["disable"] => {
            let a = keyboard_list(false, TIP_TW);
            let b = keyboard_list(false, TIP_CN);
            a.or(b)
        }
        ["set", key, value] => set_setting(&user_dir, key, value),
        ["build-s2t", out, p, c, t, h] => {
            let rd = |f: &str| std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"));
            let text = pinyin_core::script::build_s2t(&rd(p)?, &rd(c)?, &rd(t)?, &rd(h)?);
            std::fs::write(out, text).map_err(|e| e.to_string())?;
            println!("Wrote {out}");
            Ok(())
        }
        ["build-dict", out, inputs @ ..] if !inputs.is_empty() => build_dict(Path::new(out), inputs),
        _ => Err(format!("unknown command. Run `pinyinctl help`.\n\n{USAGE}")),
    }
}

fn set_setting(user_dir: &Path, key: &str, value: &str) -> R {
    let mut s = pinyin_core::Settings::load(user_dir);
    match key {
        "script" => s.script = pinyin_core::Script::parse(value).ok_or("script: traditional, traditional-tw, traditional-hk or simplified")?,
        "switch_key" => s.switch_key = pinyin_core::SwitchKey::parse(value).ok_or("switch_key: shift, lshift, rshift, ctrl, capslock or none")?,
        "page_size" => s.page_size = value.parse::<usize>().map_err(|_| "page_size: 1-9")?.clamp(1, 9),
        "full_width_punct" => s.full_width_punct = matches!(value, "true" | "1" | "yes" | "on"),
        "start_in_english" => s.start_in_english = matches!(value, "true" | "1" | "yes" | "on"),
        "fuzzy" => s.fuzzy = pinyin_core::syllable::Fuzzy::parse(value),
        _ => return Err(format!("unknown setting {key}")),
    }
    s.save(user_dir).map_err(|e| e.to_string())?;
    println!("{key} = {value}");
    Ok(())
}

fn info(sys_dir: &Path, user_dir: &Path) -> R {
    println!("System dictionary: {}", sys_dir.join("sys.pyd").display());
    match SysDict::open(&sys_dir.join("sys.pyd")) {
        Ok(d) => println!("  {} entries", d.len()),
        Err(e) => println!("  not loaded: {e}"),
    }
    println!("User folder: {}", user_dir.display());
    let s = UserStore::open(user_dir);
    let active: Vec<_> = s.data().active().collect();
    println!(
        "  {} learned words, {} custom words, {} hidden words",
        active.iter().filter(|(_, e)| !e.custom).count(),
        active.iter().filter(|(_, e)| e.custom).count(),
        s.data().entries.values().filter(|e| e.deleted).count()
    );
    match pinyin_core::update::current_online_layer(user_dir).map(|p| SysDict::open(&p)) {
        Some(Ok(d)) => println!("  online layer: {} new phrases", d.len()),
        _ => println!("  online layer: none yet (run `pinyinctl update`)"),
    }
    match pinyin_sync::sync_folder(user_dir) {
        Some(f) => println!("  Google Drive: syncing through folder {}", f.display()),
        None => println!("  Google Drive: {}", if pinyin_sync::is_signed_in(user_dir) { "signed in" } else { "not set up" }),
    }
    Ok(())
}

fn try_convert(sys_dir: &Path, user_dir: &Path, words: &[&str]) -> R {
    let mut engine = Engine::load(sys_dir, user_dir);
    let settings = pinyin_core::Settings::load(user_dir);
    engine.script = settings.script;
    engine.fuzzy = settings.fuzzy;
    if !engine.has_system_dictionary() {
        eprintln!("warning: no system dictionary at {}", sys_dir.join("sys.pyd").display());
    }
    let show = |engine: &Engine, input: &str| {
        let t = std::time::Instant::now();
        let c = engine.convert(input);
        let el = t.elapsed();
        println!("{}  ({:.1} ms)", c.display, el.as_secs_f64() * 1000.0);
        for (i, cand) in c.candidates.iter().take(9).enumerate() {
            let mark = if cand.user { "*" } else { "" };
            println!("  {}. {}{mark}", i + 1, cand.text);
        }
    };
    if !words.is_empty() {
        for w in words {
            show(&engine, w);
        }
        return Ok(());
    }
    // Interactive: type pinyin then Enter to see candidates; type a digit to
    // choose (this also teaches the engine, like real typing).
    println!("Type pinyin and press Enter. Then type 1-9 to choose, or a new input. Ctrl+D to quit.");
    let mut session = Session::new(pinyin_core::Settings::load(user_dir));
    let stdin = io::stdin();
    loop {
        print!("> ");
        io::stdout().flush().ok();
        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        for ch in line.trim().chars() {
            let key = if ch == ' ' { Key::Space } else { Key::Char(ch) };
            session.process(&mut engine, key, Modifiers::default());
        }
        if let Some(c) = session.take_commit() {
            println!("committed: {c}");
        }
        if session.is_composing() {
            println!("{}", session.preedit());
            for (i, c) in session.page_view().items.iter().enumerate() {
                println!("  {}. {}{}", i + 1, c.text, if c.user { "*" } else { "" });
            }
        }
    }
    engine.user.compact().map_err(|e| e.to_string())
}

fn import(sys_dir: &Path, user_dir: &Path, file: &Path, replace: bool) -> R {
    let text = read_text_any(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut words = parse_word_list(&text);
    // Lines with just a word (no pinyin): work the pinyin out.
    let bare = words_without_pinyin(&text);
    if !bare.is_empty() {
        let e = Engine::load(sys_dir, user_dir);
        let mut unknown = 0;
        for w in bare {
            match reading::guess(&e, &w).and_then(|p| parse_key(&p)) {
                Some(k) => words.push((w, k, 1)),
                None => unknown += 1,
            }
        }
        if unknown > 0 {
            println!("{unknown} words skipped: pinyin unknown");
        }
    }
    if words.is_empty() {
        return Err("no words found in that file".into());
    }
    let mut s = UserStore::open(user_dir);
    s.compact().map_err(|e| e.to_string())?;
    // Our own TSV keeps flags and timestamps; other formats become learned words.
    let ours = text.trim_start_matches('\u{feff}').starts_with("# rust-pinyin userdict");
    let mut incoming = if ours { UserData::from_tsv(&text) } else { UserData::default() };
    if !ours {
        let now = now_unix();
        // Words are kept in Simplified (shown in your chosen script), so
        // Traditional word lists, e.g. from Google Pinyin, are converted.
        let s2t = pinyin_core::script::S2T::load(&sys_dir.join(pinyin_core::script::S2T_FILE));
        for (w, k, c) in &words {
            let simp = s2t.as_ref().map(|t| t.to_simplified(w)).unwrap_or_else(|| w.clone());
            if &simp != w && s2t.as_ref().map(|t| t.convert(&simp, pinyin_core::Script::Traditional)).as_ref() != Some(w) {
                // Keep the list's own Traditional spelling for display.
                let _ = pinyin_core::script::save_user_spelling(user_dir, &simp, w);
            }
            let w = &simp;
            incoming
                .entries
                .insert((k.clone(), w.clone()), UserEntry { count: (*c).clamp(1, 50), last_used: now, custom: false, deleted: false });
        }
    }
    let n = incoming.active().count();
    let merged = if replace { incoming } else { s.data().merge(&incoming) };
    s.replace_all(merged).map_err(|e| e.to_string())?;
    println!("Imported {n} words{}", if replace { " (replaced your dictionary)" } else { "" });
    Ok(())
}

/// Words on lines that have no pinyin (and no count), e.g. a plain word list.
fn words_without_pinyin(text: &str) -> Vec<String> {
    let is_cjk = |c: char| matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF);
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.chars().any(|c| c.is_ascii_alphabetic()) {
            continue;
        }
        let word = line.split(['\t', ',', ' ']).next().unwrap_or("").trim();
        if !word.is_empty() && word.chars().all(is_cjk) && word.chars().count() <= 12 {
            out.push(word.to_string());
        }
    }
    out
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let mut r = ureq::get(url)
        .header("User-Agent", "rust-pinyin-ime/0.1")
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    r.body_mut().with_config().limit(300 * 1024 * 1024).read_to_vec().map_err(|e| format!("{url}: {e}"))
}

fn update(sys_dir: &Path, user_dir: &Path, force: bool) -> R {
    let stamp = user_dir.join("last_update.txt");
    let last: u64 = std::fs::read_to_string(&stamp).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    if !force && now_unix().saturating_sub(last) < 6 * 86400 {
        println!("Phrases were updated less than a week ago; use --force to update now.");
        return Ok(());
    }
    let sources = load_sources(user_dir);
    if sources.is_empty() {
        return Err(format!("no sources enabled in {}", user_dir.join(pinyin_core::update::SOURCES_FILE).display()));
    }
    let mut all = Vec::new();
    let mut failures = 0;
    for s in &sources {
        print!("Downloading {} ... ", s.url);
        io::stdout().flush().ok();
        match download(&s.url).and_then(|b| parse_source(s.format, &b).map_err(|e| e.to_string())) {
            Ok(words) => {
                println!("{} words", words.len());
                all.extend(words);
            }
            Err(e) => {
                println!("failed: {e}");
                failures += 1;
            }
        }
    }
    if all.is_empty() {
        return Err("no source could be downloaded; your current phrases are unchanged".into());
    }
    let sys = SysDict::open(&sys_dir.join("sys.pyd")).ok();
    let n = install_online_layer(user_dir, sys.as_ref(), all).map_err(|e| e.to_string())?;
    std::fs::write(&stamp, now_unix().to_string()).ok();
    println!("Installed {n} phrases that the built-in dictionary did not have.");
    if failures > 0 {
        println!("{failures} source(s) failed; they will be retried next time.");
    }
    Ok(())
}

fn open_browser(url: &str) {
    #[cfg(windows)]
    {
        // "start" treats the first quoted argument as a window title.
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

fn drive(user_dir: &Path, cmd: &[&str]) -> R {
    match cmd {
        ["sign-in"] => {
            pinyin_sync::sign_in(user_dir, &open_browser)?;
            println!("Signed in. Run `pinyinctl drive sync` to sync now; the scheduled task keeps it in sync every 2 hours.");
            Ok(())
        }
        ["sign-out"] => {
            pinyin_sync::sign_out(user_dir);
            println!("Signed out of Google Drive.");
            Ok(())
        }
        ["sync"] => {
            let mut s = UserStore::open(user_dir);
            let (l, r, m) = pinyin_sync::sync(user_dir, &mut s)?;
            println!("Synced: {l} local + {r} in Google Drive -> {m} words");
            Ok(())
        }
        ["backup"] => {
            let mut s = UserStore::open(user_dir);
            let name = pinyin_sync::backup(user_dir, &mut s)?;
            println!("Saved {name}");
            Ok(())
        }
        ["folder"] => {
            match pinyin_sync::sync_folder(user_dir) {
                Some(f) => println!("Syncing through the folder {}", f.display()),
                None => println!("No sync folder set (using the Google Drive API if signed in)."),
            }
            let found = pinyin_sync::detect_drive_folders();
            if found.is_empty() {
                println!("Google Drive for desktop: no \"My Drive\" folder found.");
            }
            for f in found {
                println!("Found Google Drive for desktop: {}", f.display());
            }
            Ok(())
        }
        ["folder", "off"] => {
            pinyin_sync::set_sync_folder(user_dir, None)?;
            println!("Sync folder cleared.");
            Ok(())
        }
        ["folder", "auto"] => {
            let drive = pinyin_sync::detect_drive_folders()
                .into_iter()
                .next()
                .ok_or("Google Drive for desktop was not found. Install it from google.com/drive/download and sign in, or give a folder path.")?;
            let dir = drive.join("RustPinyin");
            pinyin_sync::set_sync_folder(user_dir, Some(&dir))?;
            println!("Syncing through {}", dir.display());
            let mut s = UserStore::open(user_dir);
            let (l, r, m) = pinyin_sync::sync(user_dir, &mut s)?;
            println!("Synced: {l} local + {r} in the folder -> {m} words");
            Ok(())
        }
        ["folder", path] => {
            pinyin_sync::set_sync_folder(user_dir, Some(Path::new(path)))?;
            println!("Syncing through {path}");
            let mut s = UserStore::open(user_dir);
            let (l, r, m) = pinyin_sync::sync(user_dir, &mut s)?;
            println!("Synced: {l} local + {r} in the folder -> {m} words");
            Ok(())
        }
        ["list"] => {
            for f in pinyin_sync::list(user_dir)? {
                println!("{}  {}  {} bytes", f.modified, f.name, f.size);
            }
            Ok(())
        }
        ["restore", rest @ ..] => {
            let replace = rest.contains(&"--replace");
            let name = rest.iter().find(|a| !a.starts_with("--")).copied();
            let mut s = UserStore::open(user_dir);
            let used = pinyin_sync::restore(user_dir, &mut s, name, replace)?;
            println!("Restored from {used}");
            Ok(())
        }
        _ => Err("usage: pinyinctl drive sign-in|sign-out|folder [auto|<path>|off]|sync|backup|list|restore [name] [--replace]".into()),
    }
}

fn maintain(sys_dir: &Path, user_dir: &Path) -> R {
    let mut s = UserStore::open(user_dir);
    s.compact().map_err(|e| e.to_string())?;
    if let Err(e) = update(sys_dir, user_dir, false) {
        eprintln!("update: {e}");
    }
    if pinyin_sync::is_configured(user_dir) {
        match pinyin_sync::sync(user_dir, &mut s) {
            Ok((_, _, m)) => println!("Google Drive sync: {m} words"),
            Err(e) => eprintln!("Google Drive sync: {e}"),
        }
    }
    Ok(())
}

/// Windows scheduled task that runs `maintain` (compact, weekly phrase update,
/// Google Drive sync): at sign-in and every 2 hours, catching up after the PC
/// was off or asleep. It runs through RustPinyinSettings.exe --maintain so no
/// console window flashes up.
fn schedule(install: bool) -> R {
    if !cfg!(windows) {
        return Err("scheduling is only available on Windows; use cron to run `pinyinctl maintain` regularly".into());
    }
    const NAME: &str = "RustPinyin Maintain";
    if !install {
        let s = std::process::Command::new("schtasks").args(["/Delete", "/F", "/TN", NAME]).status().map_err(|e| e.to_string())?;
        return if s.success() { Ok(()) } else { Err(format!("schtasks failed ({s})")) };
    }
    let exe: PathBuf = std::env::current_exe().map_err(|e| e.to_string())?;
    let gui = exe.with_file_name("RustPinyinSettings.exe");
    let (command, args) = if gui.exists() {
        (gui.display().to_string(), "--maintain".to_string())
    } else {
        (exe.display().to_string(), "maintain".to_string())
    };
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(d), Ok(u)) => format!("{d}\\{u}"),
        (_, Ok(u)) => u,
        _ => return Err("cannot tell the current user".into()),
    };
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Rust Pinyin: sync your dictionary with Google Drive and update popular phrases.</Description></RegistrationInfo>
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Delay>PT2M</Delay></LogonTrigger>
    <TimeTrigger>
      <StartBoundary>2026-01-01T00:00:00</StartBoundary>
      <Enabled>true</Enabled>
      <Repetition><Interval>PT2H</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition>
    </TimeTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <ExecutionTimeLimit>PT30M</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>{}</Command><Arguments>{}</Arguments></Exec>
  </Actions>
</Task>
"#,
        esc(&command),
        esc(&args),
        user = esc(&user)
    );
    // schtasks wants the XML file in UTF-16 with a byte order mark.
    let mut bytes = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let file = std::env::temp_dir().join(format!("rustpinyin-task-{}.xml", std::process::id()));
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    let status = std::process::Command::new("schtasks").args(["/Create", "/F", "/TN", NAME, "/XML"]).arg(&file).status();
    let _ = std::fs::remove_file(&file);
    match status {
        Ok(s) if s.success() => {
            println!("Scheduled: sync and updates at sign-in and every 2 hours.");
            Ok(())
        }
        Ok(s) => Err(format!("schtasks failed ({s})")),
        Err(e) => Err(e.to_string()),
    }
}

fn build_dict(out: &Path, inputs: &[&str]) -> R {
    let mut items = Vec::new();
    for f in inputs {
        let text = read_text_any(Path::new(f)).map_err(|e| format!("{f}: {e}"))?;
        let words = parse_word_list(&text);
        println!("{f}: {} words", words.len());
        items.extend(words.into_iter().map(|(w, k, c)| (w, k, c as f64)));
    }
    let tmp = out.with_extension("pyd.tmp");
    let mut w = io::BufWriter::new(std::fs::File::create(&tmp).map_err(|e| e.to_string())?);
    let n = write_sys_dict(items, &mut w).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())?;
    drop(w);
    std::fs::rename(&tmp, out).map_err(|e| e.to_string())?;
    // Check that it loads.
    SysDict::open(out).map_err(|e| format!("built file does not load: {e}"))?;
    println!("Wrote {n} entries to {}", out.display());
    Ok(())
}

/// Adds or removes the input method in the current user's keyboard list using
/// `InstallLayoutOrTip` from input.dll (what Settings does).
// Must match pinyin-tsf's CLSID_TEXT_SERVICE, GUID_PROFILE_TW and GUID_PROFILE.
const TIP_TW: &str = "0404:{A03817CF-C24D-4E79-8CDB-80CC5CD3A841}{91DADA08-8CD6-40A4-85B3-EB87BE396D80}";
const TIP_CN: &str = "0804:{A03817CF-C24D-4E79-8CDB-80CC5CD3A841}{76C76085-447B-4F2C-808E-5A07D17343DB}";

fn keyboard_list(add: bool, tip: &str) -> R {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let tip_str = tip;
        let lib: Vec<u16> = "input.dll\0".encode_utf16().collect();
        let arg: Vec<u16> = tip_str.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let h = LoadLibraryW(lib.as_ptr());
            if h.is_null() {
                return Err("input.dll not found".into());
            }
            let Some(f) = GetProcAddress(h, c"InstallLayoutOrTip".as_ptr().cast()) else {
                return Err("InstallLayoutOrTip not found".into());
            };
            let f: unsafe extern "system" fn(*const u16, u32) -> i32 = std::mem::transmute(f);
            const ILOT_UNINSTALL: u32 = 0x1;
            if f(arg.as_ptr(), if add { 0 } else { ILOT_UNINSTALL }) == 0 {
                return Err("Windows refused to change the keyboard list".into());
            }
        }
        println!("{}", if add { "Rust Pinyin added to your keyboards (Win+Space to switch)." } else { "Rust Pinyin removed from your keyboards." });
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (add, tip);
        Err("only available on Windows".into())
    }
}
