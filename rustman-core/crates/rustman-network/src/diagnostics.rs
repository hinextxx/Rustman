//! Transport diagnostics must not repeat URLs containing credentials or query tokens.

pub(crate) fn http_error_message(error: reqwest::Error) -> String {
    if let Some(message) = tls_error_message(&error) {
        return message.into();
    }
    if error.is_timeout() {
        "HTTP request timed out; check the service and request timeout".into()
    } else if error.is_connect() {
        "Connection failed; check the endpoint, proxy, and TLS certificate trust".into()
    } else {
        error.without_url().to_string()
    }
}

fn tls_error_message(error: &(dyn std::error::Error + 'static)) -> Option<&'static str> {
    let mut source = Some(error);
    while let Some(error) = source {
        if let Some(error) = error.downcast_ref::<rustls::Error>() {
            use rustls::{CertificateError as C, Error as E};
            return Some(match error {
                E::InvalidCertificate(C::UnknownIssuer) => "TLS issuer is not trusted; select a profile containing the server CA",
                E::InvalidCertificate(C::Expired | C::ExpiredContext { .. }) => "TLS certificate has expired",
                E::InvalidCertificate(C::NotValidForName | C::NotValidForNameContext { .. }) => "TLS certificate does not match the request hostname",
                E::NoCertificatesPresented | E::AlertReceived(_) => "TLS peer rejected the handshake; check the client certificate and server trust policy",
                _ => "TLS certificate verification or handshake failed",
            });
        }
        source = error.source();
    }
    None
}
