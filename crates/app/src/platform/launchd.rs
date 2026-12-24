//! Reads launchd's service definitions offline: the property lists in the
//! LaunchDaemons and LaunchAgents folders, for the ports their `Sockets`
//! ask launchd to listen on.
//!
//! The files are data, never code: ChiBeChi runs nothing they name, follows
//! no link to another file, reads each file only up to a size limit, and
//! skips any file it cannot read or understand.
//!
//! A definition's `Disabled` key is not read: it is only the default, and
//! System Settings turns services such as File Sharing on through launchd's
//! own list of overrides, which only root can read. A port that launchd
//! holds shows the service is on.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Cursor, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use chibechi_core::{LaunchdService, Protocol, TcpState, Value as Label, Volume};
use plist::{Dictionary, Value};

use super::processes::volume_of;

/// The folders launchd loads service definitions from, and whether macOS
/// ships the definitions in each. A definition ships with macOS only when
/// it is also on the sealed, read-only system volume, which only macOS can
/// write to.
const FOLDERS: [(&str, bool); 4] = [
    ("/System/Library/LaunchDaemons", true),
    ("/System/Library/LaunchAgents", true),
    ("/Library/LaunchDaemons", false),
    ("/Library/LaunchAgents", false),
];

/// The list of port names, such as "microsoft-ds" for 445.
const PORT_NAMES_FILE: &str = "/etc/services";

/// The largest definition ChiBeChi reads. The biggest on macOS 27.3 is a
/// few kilobytes.
const MAX_DEFINITION_BYTES: u64 = 256 * 1024;

/// The largest port name list ChiBeChi reads. macOS 27.3's is 678 KB.
const MAX_PORT_NAMES_BYTES: u64 = 4 * 1024 * 1024;

/// The most definitions ChiBeChi reads from one folder. macOS 27.3 has
/// about 450 in the biggest.
const MAX_FILES_PER_FOLDER: usize = 4096;

/// The longest label ChiBeChi shows.
const MAX_LABEL_CHARS: usize = 128;

const TCP: Protocol = Protocol::Tcp(TcpState::Listen);

/// Every TCP and UDP port that a definition in [`FOLDERS`] asks launchd to
/// listen on, in folder and file name order.
pub(super) fn read_services() -> Vec<LaunchdService> {
    let port_names = read_limited(Path::new(PORT_NAMES_FILE), MAX_PORT_NAMES_BYTES)
        .map(|(_, bytes)| port_names(&String::from_utf8_lossy(&bytes)))
        .unwrap_or_default();
    let mut services = Vec::new();
    for (folder, in_macos_folder) in FOLDERS {
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        let mut paths: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "plist")
            })
            .take(MAX_FILES_PER_FOLDER)
            .collect();
        paths.sort();
        for path in paths {
            let Some((file, bytes)) = read_limited(&path, MAX_DEFINITION_BYTES) else {
                continue;
            };
            // The same volume rule as for a System Process (#7), read from
            // the open file.
            let ships_with_macos = in_macos_folder
                && volume_of(&file, &path.to_string_lossy()) == Label::Available(Volume::System);
            services.extend(services_in(&bytes, ships_with_macos, &port_names));
        }
    }
    services
}

/// The regular file at `path`, open, and its bytes, or `None` when it is
/// not one, cannot be read or is bigger than `limit`. A link is not
/// followed, and a FIFO or device never blocks the read.
fn read_limited(path: &Path, limit: u64) -> Option<(File, Vec<u8>)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    // The file may grow after the check.
    (&file).take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some((file, bytes))
}

/// The ports the definition in `bytes` asks launchd to listen on.
fn services_in(
    bytes: &[u8],
    ships_with_macos: bool,
    port_names: &HashMap<(String, Protocol), u16>,
) -> Vec<LaunchdService> {
    // Most definitions ask for no socket, so skip parsing them. The key is
    // plain text in both the XML and the binary form.
    if !bytes
        .windows(b"Sockets".len())
        .any(|window| window == b"Sockets")
    {
        return Vec::new();
    }
    let Ok(Value::Dictionary(definition)) = Value::from_reader(Cursor::new(bytes)) else {
        return Vec::new();
    };
    let Some(label) = definition
        .get("Label")
        .and_then(Value::as_string)
        .filter(|label| is_plain_label(label))
    else {
        return Vec::new();
    };
    let Some(sockets) = definition.get("Sockets").and_then(Value::as_dictionary) else {
        return Vec::new();
    };
    // Each entry is one socket, or a list of them.
    sockets
        .values()
        .flat_map(|entry| match entry {
            Value::Dictionary(socket) => vec![socket],
            Value::Array(list) => list.iter().filter_map(Value::as_dictionary).collect(),
            _ => Vec::new(),
        })
        .filter_map(|socket| port(socket, port_names))
        .map(|(port, protocol)| LaunchdService {
            label: label.to_owned(),
            port,
            protocol,
            ships_with_macos,
        })
        .collect()
}

/// Whether `label` is safe to show as it is: short, printable ASCII with
/// no spaces, as launchd labels are. Anything else could hide control or
/// look-alike characters.
fn is_plain_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= MAX_LABEL_CHARS
        && label.bytes().all(|byte| byte.is_ascii_graphic())
}

/// The TCP or UDP port a socket of a definition listens on, or `None` for
/// a Unix domain socket, a socket that connects out instead of listening,
/// or one ChiBeChi cannot read.
fn port(
    socket: &Dictionary,
    port_names: &HashMap<(String, Protocol), u16>,
) -> Option<(u16, Protocol)> {
    let text = |key: &str| socket.get(key).and_then(Value::as_string);
    if socket.contains_key("SockPathName") || text("SockFamily") == Some("Unix") {
        return None;
    }
    if socket.get("SockPassive").and_then(Value::as_boolean) == Some(false) {
        return None;
    }
    let protocol = match (text("SockType"), text("SockProtocol")) {
        (Some("dgram"), _) | (None, Some("UDP")) => Protocol::Udp,
        (Some("stream") | None, _) => TCP,
        _ => return None,
    };
    let port = match socket.get("SockServiceName")? {
        Value::String(name) => match name.parse() {
            Ok(number) => number,
            Err(_) => *port_names.get(&(name.clone(), protocol))?,
        },
        Value::Integer(number) => u16::try_from(number.as_unsigned()?).ok()?,
        _ => return None,
    };
    (port != 0).then_some((port, protocol))
}

/// The port of each name and alias in a port name list (`/etc/services`):
/// lines of "name port/protocol aliases", with "#" comments. The first line
/// for a name wins.
fn port_names(text: &str) -> HashMap<(String, Protocol), u16> {
    let mut names = HashMap::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let mut words = line.split_whitespace();
        let (Some(name), Some(port)) = (words.next(), words.next()) else {
            continue;
        };
        let Some((port, protocol)) = port.split_once('/') else {
            continue;
        };
        let protocol = match protocol {
            "tcp" => TCP,
            "udp" => Protocol::Udp,
            _ => continue,
        };
        let Ok(port) = port.parse::<u16>() else {
            continue;
        };
        for name in std::iter::once(name).chain(words) {
            names.entry((name.to_owned(), protocol)).or_insert(port);
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    use super::*;

    const PORT_NAMES: &str = "\
# Network services, Internet style
microsoft-ds    445/udp     # Microsoft-DS
microsoft-ds    445/tcp     # Microsoft-DS
ssh              22/udp     # SSH Remote Login Protocol
ssh              22/tcp     # SSH Remote Login Protocol
netbios-ns      137/udp     nbns # NETBIOS Name Service
";

    /// A definition with `label` and these `Sockets` entries, as XML.
    fn definition(label: &str, sockets: &str) -> Vec<u8> {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>{label}</string>
<key>ProgramArguments</key><array><string>/usr/sbin/tool</string></array>
<key>Sockets</key><dict>{sockets}</dict>
</dict></plist>"#
        )
        .into_bytes()
    }

    fn ports_of(bytes: &[u8]) -> Vec<(String, u16, Protocol)> {
        services_in(bytes, true, &port_names(PORT_NAMES))
            .into_iter()
            .map(|service| (service.label, service.port, service.protocol))
            .collect()
    }

    #[test]
    fn a_port_name_becomes_its_number_for_the_sockets_protocol() {
        let smbd = definition(
            "com.apple.smbd",
            "<key>direct</key><dict><key>SockServiceName</key><string>microsoft-ds</string></dict>",
        );
        let netbios = definition(
            "com.apple.netbiosd",
            "<key>names</key><dict><key>SockServiceName</key><string>nbns</string>\
             <key>SockType</key><string>dgram</string></dict>",
        );

        assert_eq!(ports_of(&smbd), [("com.apple.smbd".into(), 445, TCP)]);
        assert_eq!(
            ports_of(&netbios),
            [("com.apple.netbiosd".into(), 137, Protocol::Udp)]
        );
    }

    #[test]
    fn a_port_number_as_text_or_integer_and_a_list_of_sockets_all_count() {
        let bytes = definition(
            "com.example.tool",
            "<key>one</key><dict><key>SockServiceName</key><string>1640</string></dict>\
             <key>many</key><array>\
             <dict><key>SockServiceName</key><integer>8021</integer></dict>\
             <dict><key>SockServiceName</key><string>ssh</string>\
             <key>SockProtocol</key><string>UDP</string></dict>\
             </array>",
        );

        let mut ports = ports_of(&bytes);
        ports.sort_by_key(|(_, port, _)| *port);

        assert_eq!(
            ports,
            [
                ("com.example.tool".into(), 22, Protocol::Udp),
                ("com.example.tool".into(), 1640, TCP),
                ("com.example.tool".into(), 8021, TCP),
            ]
        );
    }

    #[test]
    fn unix_sockets_outgoing_sockets_and_unknown_names_are_left_out() {
        let bytes = definition(
            "com.example.tool",
            "<key>unix</key><dict><key>SockPathName</key><string>/var/run/tool</string></dict>\
             <key>out</key><dict><key>SockServiceName</key><string>ssh</string>\
             <key>SockPassive</key><false/></dict>\
             <key>unknown</key><dict><key>SockServiceName</key><string>no-such-name</string></dict>\
             <key>zero</key><dict><key>SockServiceName</key><string>0</string></dict>\
             <key>odd</key><dict><key>SockServiceName</key><string>ssh</string>\
             <key>SockType</key><string>seqpacket</string></dict>",
        );

        assert!(ports_of(&bytes).is_empty());
    }

    #[test]
    fn a_damaged_or_strange_definition_gives_no_service() {
        let sockets = "<key>s</key><dict><key>SockServiceName</key><string>ssh</string></dict>";
        for bytes in [
            b"Sockets but no property list".to_vec(),
            b"<plist><array><string>Sockets</string></array></plist>".to_vec(),
            definition("", sockets),
            definition("com.example.tool\u{202e}dbms", sockets),
            definition("com example tool", sockets),
            definition(&"a".repeat(MAX_LABEL_CHARS + 1), sockets),
        ] {
            assert!(
                ports_of(&bytes).is_empty(),
                "{}",
                String::from_utf8_lossy(&bytes)
            );
        }
    }

    #[test]
    fn a_binary_definition_reads_like_an_xml_one() {
        let xml = definition(
            "com.openssh.sshd",
            "<key>Listeners</key><dict><key>SockServiceName</key><string>ssh</string></dict>",
        );
        let value = Value::from_reader(Cursor::new(&xml)).unwrap();
        let mut binary = Vec::new();
        value.to_writer_binary(&mut binary).unwrap();

        assert_eq!(ports_of(&binary), [("com.openssh.sshd".into(), 22, TCP)]);
    }

    #[test]
    fn only_a_regular_file_within_the_limit_is_read() {
        let folder = std::env::temp_dir().join(format!("chibechi-launchd-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let small = folder.join("small.plist");
        let big = folder.join("big.plist");
        let link = folder.join("link.plist");
        let fifo = folder.join("fifo.plist");
        fs::write(&small, b"12345").unwrap();
        fs::write(&big, vec![b'x'; 11]).unwrap();
        std::os::unix::fs::symlink(&small, &link).unwrap();
        let fifo_path = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `fifo_path` is a valid C string.
        assert_eq!(unsafe { libc::mkfifo(fifo_path.as_ptr(), 0o600) }, 0);

        let read = |path: &Path| read_limited(path, 10).map(|(_, bytes)| bytes);
        assert_eq!(read(&small), Some(b"12345".to_vec()));
        assert_eq!(read(&big), None);
        assert_eq!(read(&link), None);
        // A FIFO with no writer would block a plain open forever.
        assert_eq!(read(&fifo), None);
        assert_eq!(read(&folder), None);

        fs::remove_dir_all(&folder).unwrap();
    }
}
