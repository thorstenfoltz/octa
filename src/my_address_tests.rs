use super::*;

#[test]
fn an_answer_of_the_asked_family_is_the_address() {
    assert_eq!(
        parse_answer("203.0.113.7\n", Family::V4)
            .unwrap()
            .to_string(),
        "203.0.113.7"
    );
    assert_eq!(
        parse_answer(" 2001:db8::1 ", Family::V6)
            .unwrap()
            .to_string(),
        "2001:db8::1"
    );
    // The v4 address written as v6 is still the v4 one.
    assert_eq!(
        parse_answer("::ffff:203.0.113.7", Family::V4)
            .unwrap()
            .to_string(),
        "203.0.113.7"
    );
}

#[test]
fn anything_else_is_refused() {
    assert!(parse_answer("2001:db8::1", Family::V4).is_err());
    assert!(parse_answer("203.0.113.7", Family::V6).is_err());
    assert!(parse_answer("<html>busy</html>", Family::V4).is_err());
    assert!(parse_answer("", Family::V6).is_err());
}

/// Nothing is sent, so this runs anywhere: an answer, when there is one, is
/// of the asked family and never the unspecified address.
#[test]
fn a_local_address_is_of_its_family() {
    if let Some(ip) = local_address(Family::V4) {
        assert!(ip.is_ipv4() && !ip.is_unspecified());
    }
    if let Some(ip) = local_address(Family::V6) {
        assert!(ip.is_ipv6() && !ip.is_unspecified());
    }
}

/// One failed try is not the end: the next server is asked, and only when all
/// fail does the reason of each come back.
#[test]
fn a_failed_try_goes_on_to_the_next_server() {
    let urls = lookup_urls(Family::V4);
    let mut asked = Vec::new();
    let ip = first_answer(&urls, |url| {
        asked.push(url.to_string());
        match asked.len() {
            1 => bail!("timeout"),
            _ => parse_answer("203.0.113.7", Family::V4),
        }
    });
    assert_eq!(ip.unwrap().to_string(), "203.0.113.7");
    assert_eq!(asked, urls[..2]);

    let e = first_answer(&urls, |_| bail!("timeout")).unwrap_err();
    let lines: Vec<String> = urls.iter().map(|u| format!("{u}: timeout")).collect();
    assert_eq!(format!("{e:#}"), lines.join("\n"));
}
