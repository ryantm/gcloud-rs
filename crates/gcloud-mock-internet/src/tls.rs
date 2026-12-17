use anyhow::Result;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType,
};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub struct MockCa {
    ca_cert_pem: String,
    ca_cert: rcgen::Certificate,
    ca_key: KeyPair,
    host_configs: Mutex<HashMap<String, Arc<ServerConfig>>>,
}

impl MockCa {
    pub fn generate() -> Result<Self> {
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params.use_authority_key_identifier_extension = true;
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, "gcloud-rs Mock GCloud Internet Root CA");
        dn.push(DnType::OrganizationName, "gcloud-rs");
        params.distinguished_name = dn;

        let ca_key = KeyPair::generate()?;
        let ca_cert = params.self_signed(&ca_key)?;
        let ca_cert_pem = ca_cert.pem();

        Ok(Self {
            ca_cert_pem,
            ca_cert,
            ca_key,
            host_configs: Mutex::new(HashMap::new()),
        })
    }

    pub fn ca_pem(&self) -> &str {
        &self.ca_cert_pem
    }

    pub fn write_ca_pem(&self, path: &Path) -> Result<()> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(path, &self.ca_cert_pem)?;
        Ok(())
    }

    /// Return (and cache) a rustls `ServerConfig` with a leaf cert signed for `host`.
    #[allow(deprecated)]
    pub fn server_config_for_host(&self, host: &str) -> Result<Arc<ServerConfig>> {
        let mut cache = self.host_configs.lock().unwrap();
        if let Some(cfg) = cache.get(host) {
            return Ok(cfg.clone());
        }

        let mut leaf_params = CertificateParams::new(vec![host.to_string()])?;
        leaf_params.is_ca = IsCa::NoCa;
        leaf_params.use_authority_key_identifier_extension = true;
        leaf_params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyEncipherment,
        ];
        leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        leaf_params.subject_alt_names = vec![
            SanType::DnsName(host.try_into()?),
            SanType::DnsName("*.googleapis.com".try_into()?),
        ];
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, host);
        leaf_params.distinguished_name = dn;

        let leaf_key = KeyPair::generate()?;
        let leaf_cert = leaf_params.signed_by(&leaf_key, &self.ca_cert, &self.ca_key)?;

        let cert_chain = vec![
            CertificateDer::from(leaf_cert.der().to_vec()),
            CertificateDer::from(self.ca_cert.der().to_vec()),
        ];
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));

        let cfg =
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()?
                .with_no_client_auth()
                .with_single_cert(cert_chain, key_der)?;

        let arc = Arc::new(cfg);
        cache.insert(host.to_string(), arc.clone());
        Ok(arc)
    }
}
