//! Words an alert and builds the request body each destination expects.
//!
//! Everything a program gave Rex is untrusted: its short name as much as its
//! text. Each is sent as literal text inside the destination's code mark-up,
//! where neither Telegram nor Discord makes a link, a mention or a command of
//! it. ntfy is sent plain text, which it shows without mark-up; there every
//! `.` and `:` is broken instead, so that an app cannot make an address of it.
//! The text is also one line, cut short, and has every `@` broken; and
//! Discord is told outright to notify no user, role or group.

use super::event::{Alert, Waiting};
use super::{Content, Destination, Kind, Settings};
use crate::rex::json;

/// The message `milo alerts test` sends. No Rex alert is involved in it.
pub(crate) const TEST: &str =
    "Milo test: Rex alert mirroring can reach this destination. This is not a Rex alert, and nothing else was sent.";
/// How much of a program's own text is sent, in characters.
const TEXT_LIMIT: usize = 300;
const MILO_BLUE: u32 = 0x4582f9;
const MILO_ICON: &str = "https://usemilo.net/apple-touch-icon.png";

/// UTC send time for Discord's localized embed footer, fixed across delivery retries.
#[cfg(unix)]
fn discord_timestamp() -> String {
    let now = libc::time_t::try_from(crate::when::now()).unwrap_or(0);
    let mut utc = std::mem::MaybeUninit::uninit();
    // SAFETY: both pointers are valid for this call, which writes nothing outside the tm.
    if unsafe { libc::gmtime_r(&now, utc.as_mut_ptr()) }.is_null() {
        return String::new();
    }
    // SAFETY: gmtime_r succeeded, which initializes the entire tm.
    let utc = unsafe { utc.assume_init() };
    format!(
        ",\"timestamp\":\"{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z\"",
        utc.tm_year + 1900,
        utc.tm_mon + 1,
        utc.tm_mday,
        utc.tm_hour,
        utc.tm_min,
        utc.tm_sec
    )
}

/// UTC send time for Discord's localized embed footer, fixed across delivery retries.
#[cfg(windows)]
fn discord_timestamp() -> String {
    let now = crate::when::now();
    let (days, seconds) = (now.div_euclid(crate::when::DAY), now.rem_euclid(crate::when::DAY));
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        ",\"timestamp\":\"{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z\"",
        seconds / 3600,
        seconds % 3600 / 60,
        seconds % 60
    )
}

/// The message for one alert, in the destination's own mark-up. `unsent`
/// counts alerts dropped since the last one sent.
pub(crate) fn text(alert: &Alert, content: Content, unsent: u32, destination: Destination) -> String {
    let (subject, action) = match (alert.kind, alert.waiting) {
        (Kind::Blocked, Some(Waiting::Permission)) => (alert.app.as_deref(), "is waiting for permission"),
        (Kind::Blocked, Some(Waiting::Question)) => (alert.app.as_deref(), "is waiting for an answer"),
        (Kind::Blocked, Some(Waiting::Auth)) => (alert.app.as_deref(), "is waiting for you to sign in"),
        (Kind::Blocked, None) => (alert.app.as_deref(), "is waiting for you"),
        (Kind::Error, _) => (alert.app.as_deref(), "reported an error"),
        (Kind::Done, _) => (alert.app.as_deref(), "finished"),
        (Kind::Notification, _) => (None, "sent a notification"),
        (Kind::Bell, _) => (None, "rang its bell"),
    };
    let fallback = if alert.kind == Kind::Bell { "a terminal" } else { "a program" };
    let subject = subject.map(|name| literal(name, destination));
    let subject = subject.as_deref().unwrap_or(fallback);
    let mut message = match destination {
        Destination::Telegram => format!("Rex: {subject} {action}"),
        Destination::Discord => format!("{subject} **{action}**"),
        Destination::Ntfy => format!("{subject} {action}"),
    };
    if let Some(label) = &alert.origin {
        message.push_str(" · ");
        message.push_str(&literal(label, destination));
    }
    if content == Content::Text {
        let said = plain(&alert.text);
        if !said.is_empty() {
            message.push('\n');
            message.push_str(&literal(&said, destination));
        }
    }
    if unsent > 0 {
        let were = if unsent == 1 { "alert was" } else { "alerts were" };
        message.push_str(&format!("\n({unsent} earlier {were} not sent.)"));
    }
    message
}

/// Text a program supplied, marked as code so that the destination shows it
/// as it is. Telegram reads the message as HTML, where code holds no link,
/// mention or command; Discord reads Markdown, where a code span holds none
/// either and ends only at a backtick. ntfy reads no mark-up at all, but its
/// apps may turn an address into a link, so no `.` or `:` is left whole.
fn literal(text: &str, destination: Destination) -> String {
    match destination {
        Destination::Telegram => {
            let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            format!("<code>{escaped}</code>")
        }
        Destination::Discord => format!("`{}`", text.replace('`', "'")),
        Destination::Ntfy => text.replace('.', ".\u{200b}").replace(':', ":\u{200b}"),
    }
}

/// Characters that show nothing, or reorder, hide or pad what follows.
/// One of them is what breaks `@` below, so none may arrive already in place.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}' | '\u{feff}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e01ef}'
        )
}

/// A program's text as one short line that mentions nobody.
fn plain(text: &str) -> String {
    let mut line = String::new();
    for (count, c) in text.chars().map(|c| if hidden(c) { ' ' } else { c }).enumerate() {
        if count == TEXT_LIMIT {
            line.push('…');
            break;
        }
        line.push(c);
        if c == '@' {
            line.push('\u{200b}');
        }
    }
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a message is about, as Discord and ntfy title it.
fn heading(kind: Option<Kind>, text: &str) -> &'static str {
    match kind {
        Some(Kind::Blocked) => "Needs attention",
        Some(Kind::Error) => "Program error",
        Some(Kind::Done) => "Finished",
        Some(Kind::Notification) => "Notification",
        Some(Kind::Bell) => "Terminal bell",
        None if text == TEST => "Connection test",
        None => "Forwarding status",
    }
}

/// The JSON a destination's send request takes. `recipient` is the Telegram
/// chat or the ntfy topic; a Discord webhook names its channel itself.
pub(crate) fn body(destination: Destination, recipient: &str, text: &str, kind: Option<Kind>) -> String {
    match destination {
        // A public channel is named as a string; any other chat by its number.
        Destination::Telegram => {
            let chat = if recipient.starts_with('@') { json(recipient) } else { recipient.to_owned() };
            format!(
                "{{\"chat_id\":{chat},\"text\":{},\"parse_mode\":\"HTML\",\"link_preview_options\":{{\"is_disabled\":true}}}}",
                json(text)
            )
        }
        Destination::Discord => {
            let test = kind.is_none() && text == TEST;
            let title = heading(kind, text);
            let color = match kind {
                Some(Kind::Blocked) => 0xe5a53b,
                Some(Kind::Error) => 0xd95363,
                Some(Kind::Done) => 0x369b73,
                _ => MILO_BLUE,
            };
            // Discord puts the icon to the left of the author line, not the title.
            let description = if test { "**Connected.** Milo can send Rex alerts to this channel." } else { text };
            format!(
                "{{\"embeds\":[{{\"author\":{{\"name\":\"milo - {title}\",\"icon_url\":\"{MILO_ICON}\"}},\"color\":{color},\"description\":{}{}}}],\"allowed_mentions\":{{\"parse\":[]}}}}",
                json(description),
                discord_timestamp()
            )
        }
        // Plain text, without an icon: the phone would fetch one from its address for each message.
        Destination::Ntfy => {
            let (priority, tag) = match kind {
                Some(Kind::Blocked) => (4, "warning"),
                Some(Kind::Error) => (4, "x"),
                Some(Kind::Done) => (3, "white_check_mark"),
                Some(Kind::Notification) => (3, "speech_balloon"),
                Some(Kind::Bell) => (3, "bell"),
                None => (3, "information_source"),
            };
            format!(
                "{{\"topic\":{},\"title\":\"milo - {}\",\"message\":{},\"priority\":{priority},\"tags\":[\"{tag}\"]}}",
                json(recipient),
                heading(kind, text),
                json(text)
            )
        }
    }
}

/// Independent of program text: Rex labels can reveal names chosen by the user.
pub(crate) fn origin_disclosure(origin: bool) -> &'static str {
    if origin {
        "Origin label: on. Milo adds a short Rex session label when it can verify the event's session. This can \
         reveal a name you use in Rex."
    } else {
        "Origin label: off. Milo adds no Rex session label."
    }
}

/// What a selected alert can send with these settings.
pub(crate) fn sends(settings: &Settings) -> String {
    let content = match settings.content {
        Content::Metadata => "No text from the program is sent.",
        Content::Text => {
            "Also sends up to 300 characters of the text the program gave Rex, which can name files or quote a prompt."
        }
    };
    format!(
        "Sends the alert kind and the program's short name, if available. {content} {}",
        origin_disclosure(settings.origin)
    )
}

/// The chosen events and payload, even if no events are currently selected.
pub(crate) fn disclosure(settings: &Settings) -> String {
    let kinds: Vec<_> = Kind::ALL
        .into_iter()
        .filter(|&kind| settings.mirrors(kind))
        .map(|kind| format!("{} ({})", kind.name(), kind.meaning()))
        .collect();
    let payload = sends(settings);
    if kinds.is_empty() {
        return format!(
            "Mirrors: nothing. Choose kinds with milo alerts events, such as blocked,error,done.\nIf selected: {payload}"
        );
    }
    format!("Mirrors: {}.\n{payload}", kinds.join(", "))
}
