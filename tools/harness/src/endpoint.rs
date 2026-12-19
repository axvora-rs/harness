//! Provider-independent validation for loopback HTTP endpoints.

/// Accept only HTTP endpoints bound to a numeric loopback address.
pub(crate) fn is_loopback_http_endpoint(endpoint: &str) -> bool {
    let Some(rest) = endpoint.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((host, suffix)) = bracketed.split_once(']') else {
            return false;
        };
        let port = suffix.strip_prefix(':');
        if !suffix.is_empty() && port.is_none() {
            return false;
        }
        (host, port)
    } else {
        match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let valid_port = port
        .is_none_or(|port| !port.is_empty() && port.parse::<u16>().is_ok_and(|value| value != 0));
    valid_port
        && (host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
            || host
                .parse::<std::net::Ipv6Addr>()
                .is_ok_and(|ip| ip.is_loopback()))
}

#[cfg(test)]
mod tests {
    use super::is_loopback_http_endpoint;

    #[test]
    fn accepts_numeric_loopback_only() {
        for endpoint in ["http://127.0.0.1:11434", "http://[::1]:8000"] {
            assert!(is_loopback_http_endpoint(endpoint), "{endpoint}");
        }
        for endpoint in [
            "https://127.0.0.1",
            "http://localhost:11434",
            "http://192.168.1.2:11434",
            "http://127.0.0.1.evil.test",
            "http://user@127.0.0.1",
            "http://127.0.0.1:bad",
            "http://127.0.0.1:0",
            "http://[::1]:bad",
        ] {
            assert!(!is_loopback_http_endpoint(endpoint), "{endpoint}");
        }
    }
}
