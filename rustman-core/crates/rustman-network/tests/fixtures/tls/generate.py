"""Regenerate PUBLIC loopback-only test keys; not part of builds or test execution."""
from pathlib import Path
from datetime import datetime, timezone
import ipaddress
from cryptography import x509
from cryptography.x509.oid import NameOID, ExtendedKeyUsageOID
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec

OUT = Path(__file__).parent
BEGIN = datetime(2025, 1, 1, tzinfo=timezone.utc)
END = datetime(2040, 1, 1, tzinfo=timezone.utc)

def issue(name, ca=None, server=False, expired=False, wrong_host=False):
    key = ec.generate_private_key(ec.SECP256R1())
    subject = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "Rustman PUBLIC test " + name)])
    issuer, signing_key = (ca[0].subject, ca[1]) if ca else (subject, key)
    builder = x509.CertificateBuilder().subject_name(subject).issuer_name(issuer).public_key(key.public_key()).serial_number(x509.random_serial_number()).not_valid_before(BEGIN if not expired else datetime(2000,1,1,tzinfo=timezone.utc)).not_valid_after(END if not expired else datetime(2001,1,1,tzinfo=timezone.utc)).add_extension(x509.BasicConstraints(ca=ca is None, path_length=0 if ca is None else None), critical=True)
    if ca:
        builder = builder.add_extension(x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH if server else ExtendedKeyUsageOID.CLIENT_AUTH]), critical=False)
    if server:
        names = [x509.DNSName("other.invalid")] if wrong_host else [x509.DNSName("localhost"), x509.IPAddress(ipaddress.ip_address("127.0.0.1")), x509.IPAddress(ipaddress.ip_address("::1"))]
        builder = builder.add_extension(x509.SubjectAlternativeName(names), critical=False)
    cert = builder.sign(signing_key, hashes.SHA256())
    (OUT / (name + ".pem")).write_bytes(cert.public_bytes(serialization.Encoding.PEM))
    (OUT / (name + "-key.pem")).write_bytes(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    return cert, key

ca = issue("ca")
other = issue("other-ca")
issue("server", ca, server=True)
issue("client", ca)
issue("wrong-client", other)
issue("wrong-host", ca, server=True, wrong_host=True)
issue("expired", ca, server=True, expired=True)
# Tests never need CA signing keys.
(OUT / "ca-key.pem").unlink()
(OUT / "other-ca-key.pem").unlink()
