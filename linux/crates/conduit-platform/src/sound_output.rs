//! The name of what this computer plays through ("Built-in Audio Analog Stereo"), for the sound output
//! picker. Asks PipeWire (`wpctl`), else PulseAudio (`pactl`).

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use crate::caps::find_in_path;

const LIMIT: Duration = Duration::from_secs(2);

/// `None` when neither tool is there or nothing plays sound here.
pub async fn default_output_name() -> Option<String> {
    if let Some(wpctl) = find_in_path("wpctl") {
        let name = text(&wpctl, &["inspect", "@DEFAULT_AUDIO_SINK@"]).await.and_then(|t| from_wpctl(&t));
        if name.is_some() {
            return name;
        }
    }
    let pactl = find_in_path("pactl")?;
    let sink = text(&pactl, &["get-default-sink"]).await?;
    from_pactl(&text(&pactl, &["list", "sinks"]).await?, sink.trim())
}

async fn text(bin: &Path, args: &[&str]) -> Option<String> {
    let run = tokio::process::Command::new(bin)
        .args(args)
        // `pactl` translates its labels.
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(LIMIT, run).await.ok()?.ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The description, else the nickname: `  * node.description = "Speakers"`.
fn from_wpctl(text: &str) -> Option<String> {
    let value = |key: &str| {
        text.lines().find_map(|l| {
            let v = l.trim_start_matches([' ', '\t', '*']).strip_prefix(key)?.trim_start().strip_prefix('=')?;
            clean(v.trim().trim_matches('"'))
        })
    };
    value("node.description").or_else(|| value("node.nick"))
}

/// The `Description:` of the block whose `Name:` is `sink`.
fn from_pactl(text: &str, sink: &str) -> Option<String> {
    let mut ours = false;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("Name: ") {
            ours = name == sink;
        } else if let Some(d) = line.strip_prefix("Description: ").filter(|_| ours) {
            return clean(d);
        }
    }
    None
}

fn clean(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    let name = name.trim();
    (!name.is_empty() && name != "(null)").then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipewire_names_its_default_sink() {
        let text = "id 52, type PipeWire:Interface:Node\n    alsa.card = \"0\"\n  * node.description = \"Built-in Audio Analog Stereo\"\n  * node.name = \"alsa_output.pci\"\n";
        assert_eq!(from_wpctl(text).as_deref(), Some("Built-in Audio Analog Stereo"));
        assert_eq!(from_wpctl("  * node.nick = \"Headset\"\n").as_deref(), Some("Headset"));
        assert_eq!(from_wpctl("node.description.x = \"no\"\nnode.description = \"\"\n"), None);
    }

    #[test]
    fn pulseaudio_describes_every_sink() {
        let text = "Sink #1\n\tState: SUSPENDED\n\tName: hdmi\n\tDescription: Monitor\nSink #2\n\tName: usb\n\tDescription: USB Headset\n";
        assert_eq!(from_pactl(text, "usb").as_deref(), Some("USB Headset"));
        assert_eq!(from_pactl(text, "hdmi").as_deref(), Some("Monitor"));
        assert_eq!(from_pactl(text, "gone"), None);
    }
}
