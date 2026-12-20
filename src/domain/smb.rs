//! The address of an SMB share, and recognizing it in the list of mounted file systems.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmbAddress {
    pub host: String,
    pub share: String,
    pub user: String,
}

/// Never contains the password, so it is safe to print.
impl fmt::Display for SmbAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "smb://{}@{}/{}", self.user, self.host, self.share)
    }
}

impl SmbAddress {
    /// The URL handed to the system, without user or password.
    pub fn url(&self) -> String {
        format!("smb://{}/{}", self.host, encode(&self.share))
    }

    /// The server's host name and port.
    pub fn server(&self) -> (&str, u16) {
        match self.host.rsplit_once(':').and_then(|(host, port)| Some((host, port.parse().ok()?))) {
            Some(server) => server,
            None => (&self.host, 445),
        }
    }

    /// Whether `mounted_from`, such as `//csaba@nas._smb._tcp.local/backup`, is this share and user.
    pub fn matches(&self, mounted_from: &str) -> bool {
        let Some((user, location)) = mounted_from.strip_prefix("//").and_then(|rest| rest.rsplit_once('@')) else {
            return false;
        };
        let Some((host, share)) = location.split_once('/') else { return false };
        let user = decode(user.rsplit(';').next().unwrap_or(user));
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        same(&user, &self.user)
            && same(&canonical_host(host), &canonical_host(&self.host))
            && same(&decode(share), &self.share)
    }
}

/// Finder mounts Bonjour servers as `name._smb._tcp.local`.
fn canonical_host(host: &str) -> String {
    decode(host).to_lowercase().replace("._smb._tcp.", ".").trim_end_matches('.').to_string()
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok()))
            .flatten();
        out.push(escaped.unwrap_or(bytes[i]));
        i += if escaped.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(host: &str, share: &str) -> SmbAddress {
        SmbAddress { host: host.into(), share: share.into(), user: "csaba".into() }
    }

    #[test]
    fn matches_mounts_made_by_hand_or_by_finder() {
        let nas = address("nas.local", "My Backup");
        assert!(nas.matches("//csaba@nas.local/My%20Backup"));
        assert!(nas.matches("//CSABA@NAS._smb._tcp.local/my%20backup"));
        assert!(nas.matches("//WORKGROUP;csaba@nas.local./My%20Backup"));
        assert!(!nas.matches("//other@nas.local/My%20Backup"));
        assert!(!nas.matches("//csaba@nas.local/photos"));
        assert!(!nas.matches("/dev/disk1s1"));
    }

    #[test]
    fn url_and_server() {
        assert_eq!(address("nas.local", "My Backup").url(), "smb://nas.local/My%20Backup");
        assert_eq!(address("nas.local", "b").server(), ("nas.local", 445));
        assert_eq!(address("localhost:1445", "b").server(), ("localhost", 1445));
        assert_eq!(address("nas", "b").to_string(), "smb://csaba@nas/b");
    }
}
