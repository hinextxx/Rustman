use super::{
    ClientBuilder, ConnectionOptions, MessageSecurityMode, Result, RuntimeError, SecurityPolicy,
};
use opcua::crypto::{CertificateStore, KeySize};

pub(super) fn configure(
    options: &ConnectionOptions,
) -> Result<(SecurityPolicy, MessageSecurityMode, ClientBuilder)> {
    let settings = &options.endpoint.options;
    let policy = match settings
        .get("security_policy")
        .map_or("None", String::as_str)
    {
        "None" => SecurityPolicy::None,
        "Basic256Sha256" => SecurityPolicy::Basic256Sha256,
        other => {
            return Err(RuntimeError::Connection(format!(
                "Unsupported OPC UA security policy: {other}"
            )))
        }
    };
    let mode = match settings.get("security_mode").map_or("None", String::as_str) {
        "None" => MessageSecurityMode::None,
        "Sign" => MessageSecurityMode::Sign,
        "SignAndEncrypt" => MessageSecurityMode::SignAndEncrypt,
        other => {
            return Err(RuntimeError::Connection(format!(
                "Unsupported OPC UA security mode: {other}"
            )))
        }
    };
    if (policy == SecurityPolicy::None) != (mode == MessageSecurityMode::None) {
        return Err(RuntimeError::Connection(
            "OPC UA policy and security mode must agree".into(),
        ));
    }
    if settings
        .get("trust_server_certs")
        .is_some_and(|value| value != "false")
    {
        return Err(RuntimeError::Connection("Automatic OPC UA certificate trust is not allowed; configure the trusted PKI directory".into()));
    }
    let mut builder = ClientBuilder::new();
    if policy == SecurityPolicy::None {
        if settings
            .get("username")
            .is_some_and(|value| !value.is_empty())
        {
            return Err(RuntimeError::Connection(
                "Username authentication requires a secure OPC UA policy".into(),
            ));
        }
        builder = builder.pki_dir(std::env::temp_dir().join("rustman-opcua-client"));
    } else {
        for key in ["pki_dir", "certificate_path", "private_key_path"] {
            if !settings
                .get(key)
                .is_some_and(|path| std::path::Path::new(path).is_absolute())
            {
                return Err(RuntimeError::Connection(format!(
                    "Secure OPC UA requires an absolute {key}"
                )));
            }
        }
        // Validate local identity before upstream starts discovery or a secure channel.
        // Missing keys otherwise reach an upstream secure-channel unwrap.
        for key in ["certificate_path", "private_key_path"] {
            let metadata = std::fs::metadata(&settings[key]).map_err(|_| RuntimeError::Connection("OPC UA identity file is unavailable".into()))?;
            if !metadata.is_file() || metadata.len() > 1024 * 1024 {
                return Err(RuntimeError::Connection("OPC UA identity file must be a regular file of at most 1 MiB".into()));
            }
        }
        let certificate = CertificateStore::read_cert(std::path::Path::new(&settings["certificate_path"]))
            .map_err(|_| RuntimeError::Connection("Invalid OPC UA application certificate".into()))?;
        let key = CertificateStore::read_pkey(std::path::Path::new(&settings["private_key_path"]))
            .map_err(|_| RuntimeError::Connection("Invalid OPC UA private key".into()))?;
        let public = certificate.public_key().map_err(|_| RuntimeError::Connection("Invalid OPC UA public key".into()))?;
        if !policy.is_valid_keylength(key.bit_length()) || !policy.is_valid_keylength(public.bit_length()) {
            return Err(RuntimeError::Connection("OPC UA identity key length is incompatible with the selected policy".into()));
        }
        let challenge = b"Rustman local identity pairing";
        let mut signature = vec![0; key.size()];
        let length = key.sign_sha256(challenge, &mut signature)
            .map_err(|_| RuntimeError::Connection("Cannot validate OPC UA identity pairing".into()))?;
        if !public.verify_sha256(challenge, &signature[..length]).unwrap_or(false) {
            return Err(RuntimeError::Connection("OPC UA certificate and private key do not match".into()));
        }
        builder = builder
            .pki_dir(&settings["pki_dir"])
            .certificate_path(&settings["certificate_path"])
            .private_key_path(&settings["private_key_path"]);
    }
    Ok((policy, mode, builder))
}
