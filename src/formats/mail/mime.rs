//! A MIME message (.eml, one message of an .mbox) as a Mail row plus its
//! attachments. mail-parser decodes headers, charsets and transfer
//! encodings; `body_text` turns an HTML-only body into text.

use mail_parser::{AddressList, MessageParser};

use super::{Attachment, Mail, MailBook, join};

fn addresses(a: Option<AddressList>) -> String {
    join(
        a.into_iter()
            .flat_map(|a| a.mailboxes())
            .map(|x| match (x.name(), x.address()) {
                (Some(n), Some(e)) => format!("{n} <{e}>"),
                (None, Some(e)) => e.to_string(),
                (Some(n), None) => n.to_string(),
                (None, None) => String::new(),
            }),
    )
}

/// A date the mail library leaves out: one without seconds, which the standard
/// allows, one with its month in full, and the order C programs write.
fn unusual_date(text: &str) -> Option<String> {
    use chrono::{DateTime, Datelike, NaiveDateTime};
    const FORMS: [&str; 3] = [
        "%d %B %Y %H:%M:%S",
        "%d %B %Y %H:%M",
        "%a %B %e %H:%M:%S %Y",
    ];
    let day = text.split_once(',').map_or(text, |(_, day)| day.trim());
    let mut read = FORMS
        .iter()
        .filter_map(|form| NaiveDateTime::parse_and_remainder(day, form).ok());
    let at = DateTime::parse_from_rfc2822(text)
        .map(|d| d.naive_local())
        .ok()
        .or_else(|| read.next().map(|(at, _zone)| at))
        .filter(|at| at.year() >= 1900)?;
    Some(at.format("%Y-%m-%d %H:%M:%S").to_string())
}

/// Parse `bytes` and add the message to `book`. `with_bytes` false lists
/// attachments without their contents (enough for the table picker's counts).
/// Returns whether the message is there to its end, as far as it says.
pub fn push_message(book: &mut MailBook, bytes: &[u8], folder: &str, with_bytes: bool) -> bool {
    let Some(msg) = MessageParser::default().parse(bytes) else {
        return true;
    };
    // A message in parts names the line that closes the last one.
    let boundary = msg.content_type().and_then(|c| c.attribute("boundary"));
    let whole = boundary.is_none_or(|b| {
        let end = format!("--{b}--");
        bytes.windows(end.len()).rev().any(|w| w == end.as_bytes())
    });
    // The sender's time as written in the header, without its zone.
    let sent = msg.date().and_then(|d| {
        let day = chrono::NaiveDate::from_ymd_opt(d.year.into(), d.month.into(), d.day.into())?;
        let at = day.and_hms_opt(d.hour.into(), d.minute.into(), d.second.into())?;
        Some(at.format("%Y-%m-%d %H:%M:%S").to_string())
    });
    let sent = sent.or_else(|| {
        let date = msg
            .headers()
            .into_iter()
            .find(|h| h.raw_name().eq_ignore_ascii_case("Date"))?;
        unusual_date(std::str::from_utf8(date.raw_value()).ok()?.trim())
    });
    let mail = Mail {
        folder: folder.to_string(),
        sent,
        received: None,
        from: addresses(msg.from()),
        to: addresses(msg.to()),
        cc: addresses(msg.cc()),
        subject: msg.subject().unwrap_or_default().to_string(),
        body: msg.body_text(0).map(|b| b.into_owned()).unwrap_or_default(),
        message_id: msg.message_id().unwrap_or_default().to_string(),
    };
    let atts = msg
        .attachments()
        .map(|p| {
            // An email attached inside the mail is listed by name only.
            let inner = p.nested();
            let file_name = p
                .attachment_name()
                .map(str::to_string)
                .or_else(|| inner.and_then(|m| m.subject()).map(|s| format!("{s}.eml")))
                .unwrap_or_default();
            Attachment {
                mail_id: 0,
                file_name,
                size: p.decoded_len() as i64,
                mime: p
                    .content_type()
                    .map(|c| match c.subtype() {
                        Some(s) => format!("{}/{s}", c.ctype()),
                        None => c.ctype().to_string(),
                    })
                    .unwrap_or_default(),
                content: (with_bytes && inner.is_none()).then(|| p.decoded().into_owned()),
            }
        })
        .collect();
    book.push_mail(mail, atts);
    whole
}

#[cfg(test)]
#[path = "mime_tests.rs"]
mod tests;
