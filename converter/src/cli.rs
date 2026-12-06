//! Reads apk-convert's command line into one of its three jobs.
//!
//! Used by `main.rs`, which runs whichever `Command` comes back. It uses only the standard library.
//! Main parts, in order: `Options` (everything a conversion needs), `Command` (convert, inspect or raise the
//! target Android version) and `parse()`, which turns the arguments into a command or an error message.

use std::path::PathBuf;

pub struct Options {
    pub input: PathBuf,
    pub output: PathBuf,
    pub bridge: PathBuf,
    pub standin: PathBuf,
    /// The 64-bit frame helper; without it 64-bit games are refused.
    pub pacer: Option<PathBuf>,
    pub work: PathBuf,
    /// The ABI folder the bridge, stand-ins and originals go in.
    pub abi: String,
    /// Raise the game's target Android version to at least this (phones without root refuse older ones).
    pub min_target_sdk: Option<u32>,
    /// The game's offline pack folder (offline.rs): its servers are answered on the phone.
    pub offline_pack: Option<PathBuf>,
    /// Comma-separated SHA-256 hex certificate digests allowed to call GameBridgeOfflineProvider.
    pub gamebridge_cert: Option<String>,
}

pub enum Command {
    Convert(Options),
    Inspect {
        input: PathBuf,
        base: Option<PathBuf>,
        work: PathBuf,
    },
    RaiseTarget {
        input: PathBuf,
        output: PathBuf,
        minimum: u32,
    },
}

pub fn parse() -> Result<Command, String> {
    let mut arguments = std::env::args().skip(1);
    let mut positional = Vec::new();
    let (mut bridge, mut standin, mut work, mut abi, mut base, mut pacer) = (None, None, None, None, None, None);
    let mut min_target_sdk = None;
    let mut raise_target = None;
    let mut offline_pack = None;
    let mut gamebridge_cert = None;
    let mut inspect = false;
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().ok_or(format!("{argument} needs a value"));
        match argument.as_str() {
            "--bridge" => bridge = Some(PathBuf::from(value()?)),
            "--standin" => standin = Some(PathBuf::from(value()?)),
            "--pacer" => pacer = Some(PathBuf::from(value()?)),
            "--work" => work = Some(PathBuf::from(value()?)),
            "--abi" => abi = Some(value()?),
            "--base" => base = Some(PathBuf::from(value()?)),
            "--min-target-sdk" => {
                let text = value()?;
                min_target_sdk = Some(
                    text.parse()
                        .map_err(|_| format!("--min-target-sdk needs a number, not {text}"))?,
                );
            }
            "--raise-target" => {
                let text = value()?;
                raise_target = Some(
                    text.parse()
                        .map_err(|_| format!("--raise-target needs a number, not {text}"))?,
                );
            }
            "--offline-pack" => offline_pack = Some(PathBuf::from(value()?)),
            "--gamebridge-cert" => gamebridge_cert = Some(value()?),
            "--inspect" => inspect = true,
            _ if argument.starts_with("--") => return Err(format!("unknown option {argument}")),
            _ => positional.push(PathBuf::from(argument)),
        }
    }
    let work = work.unwrap_or_else(std::env::temp_dir);
    if inspect {
        let [input]: [PathBuf; 1] = positional
            .try_into()
            .map_err(|_| "--inspect needs one <game file>".to_string())?;
        return Ok(Command::Inspect { input, base, work });
    }
    if let Some(minimum) = raise_target {
        let [input, output]: [PathBuf; 2] = positional
            .try_into()
            .map_err(|_| "--raise-target needs <in.apk> <out.apk>".to_string())?;
        return Ok(Command::RaiseTarget { input, output, minimum });
    }
    let [input, output]: [PathBuf; 2] = positional
        .try_into()
        .map_err(|_| "need <game.apk> <out.apk>".to_string())?;
    Ok(Command::Convert(Options {
        input,
        output,
        bridge: bridge.ok_or("--bridge is required")?,
        standin: standin.ok_or("--standin is required")?,
        pacer,
        work,
        abi: abi.unwrap_or_else(|| "arm64-v8a".into()),
        min_target_sdk,
        offline_pack,
        gamebridge_cert,
    }))
}
