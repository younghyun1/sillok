//! Open only the pinned account page or a sign-in request for the selected service.
use sillok::error::SillokError;
use url::Url;

/// Derive the path locally. Never accept a foreign redirect from a helper response.
fn address(origin: &str, request: Option<&str>) -> Result<Url, SillokError> {
    let invalid = || SillokError::operation("browser", "Check the HTTPS service address.");
    if origin.len() > 2048 || origin.contains(['\\', '\r', '\n', '\t']) {
        return Err(invalid());
    }
    let mut url = match Url::parse(origin) {
        Ok(value)
            if value.scheme() == "https"
                && value.host_str().is_some()
                && value.port() != Some(0)
                && value.username().is_empty()
                && value.password().is_none()
                && value.path() == "/"
                && value.query().is_none()
                && value.fragment().is_none() =>
        {
            value
        }
        _ => return Err(invalid()),
    };
    url.set_path("/signin/");
    if let Some(raw) = request {
        let Some(state) = raw
            .strip_prefix(url.as_str())
            .and_then(|v| v.strip_prefix('#'))
        else {
            return Err(invalid());
        };
        if !sillok_wire::authorization::valid(state) {
            return Err(invalid());
        }
        url.set_fragment(Some(state));
    }
    Ok(url)
}

/// The system browser may block while locating a desktop session. Run on the I/O pool.
pub fn open(origin: &str, request: Option<&str>) -> Result<(), SillokError> {
    let url = match address(origin, request) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    match webbrowser::open(url.as_str()) {
        Ok(()) => Ok(()),
        Err(_) => Err(SillokError::operation(
            "browser",
            "Cannot open the browser. Check your default browser and try again.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_navigation_is_bound_to_the_configured_origin() -> Result<(), SillokError> {
        let origin = "https://sillok.example.org:8443/";
        let page = match address(origin, None) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(page.as_str(), "https://sillok.example.org:8443/signin/");
        let request = format!("{page}#{}", "A".repeat(43));
        assert!(address(origin, Some(&request)).is_ok());
        assert!(address("https://other.example.org/", Some(&request)).is_err());
        assert!(address(origin, Some(&format!("{request}&another"))).is_err());
        assert!(address("https://wrong.test@right.test", None).is_err());
        assert!(address("http://example.org", None).is_err());
        Ok(())
    }
}
