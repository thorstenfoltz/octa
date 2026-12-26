//! The addresses this computer is seen at: what a firewall rule on a database
//! or a bucket has to let in.
//!
//! The address the internet sees can only be learned by asking a server out
//! there, since a router in between hides it. That is a plain GET to
//! [`SERVICE`], once over IPv4 and once over IPv6 (the agent is held to one
//! family, so each answer is that family's address), and only when the user
//! asks. One that fails is tried again on the service's other server. This computer's own addresses come from the routing table, with
//! nothing sent.

use std::net::{IpAddr, UdpSocket};
use std::time::Duration;

use anyhow::{Context, Result, bail};

/// Who is asked. Its servers are named in the privacy page and the Help.
pub const SERVICE: &str = "ipify.org";

/// The servers asked over `family`, in turn until one answers. Each answers a
/// GET with the caller's address as plain text.
fn lookup_urls(family: Family) -> [&'static str; 3] {
    let both = "https://api64.ipify.org";
    let own = match family {
        Family::V4 => "https://api.ipify.org",
        Family::V6 => "https://api6.ipify.org",
    };
    [both, own, both]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
}

/// The address servers on the internet see this computer at, asked over
/// `family` only. The error names every try.
pub fn internet_address(family: Family) -> Result<IpAddr> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .ip_family(match family {
            Family::V4 => ureq::config::IpFamily::Ipv4Only,
            Family::V6 => ureq::config::IpFamily::Ipv6Only,
        })
        .timeout_global(Some(Duration::from_secs(5)))
        .user_agent(format!("octa/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    first_answer(&lookup_urls(family), |url| {
        let text = agent
            .get(url)
            .call()
            .and_then(|mut r| r.body_mut().read_to_string())?;
        parse_answer(&text, family)
    })
}

/// The first of `urls` that answers, or why none did.
fn first_answer(urls: &[&str], mut ask: impl FnMut(&str) -> Result<IpAddr>) -> Result<IpAddr> {
    let mut failed = Vec::new();
    for url in urls {
        match ask(url) {
            Ok(ip) => return Ok(ip),
            Err(e) => failed.push(format!("{url}: {e:#}")),
        }
    }
    bail!(failed.join("\n"))
}

/// The service's answer as an address of `family`.
pub(crate) fn parse_answer(text: &str, family: Family) -> Result<IpAddr> {
    let ip: IpAddr = text
        .trim()
        .parse()
        .with_context(|| format!("the answer was {:?}, not an address", text.trim()))?;
    // A v4-mapped v6 address is the v4 one written the other way.
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    };
    if ip.is_ipv4() != (family == Family::V4) {
        bail!("the answer was {ip}, which is of the other family");
    }
    Ok(ip)
}

/// This computer's own address on its way to the internet over `family`:
/// the one the routing table picks. A UDP socket only looks the route up when
/// connected, so no packet leaves. `None` without such a route.
pub fn local_address(family: Family) -> Option<IpAddr> {
    // Public resolvers, used only as a destination for the route lookup.
    let (bind, towards) = match family {
        Family::V4 => ("0.0.0.0:0", "1.1.1.1:53"),
        Family::V6 => ("[::]:0", "[2606:4700:4700::1111]:53"),
    };
    let socket = UdpSocket::bind(bind).ok()?;
    socket.connect(towards).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

#[cfg(test)]
#[path = "my_address_tests.rs"]
mod tests;
