//! Reads launchd's service definitions offline: the property lists in the
//! LaunchDaemons and LaunchAgents folders, for the ports their `Sockets`
//! ask launchd to listen on.
//!
//! The files are data, never code: ChiBeChi runs nothing they name, resolves
//! a link the way launchd does and then opens the file with no link left in
//! its path, reads each file only up to a size limit, parses it only up to
//! limits on values, decoded bytes and nesting, and skips any file it cannot
//! read or understand. It counts each file it skips, because that file
//! could ask for any port.
//!
//! A definition's `Disabled` key is not read: it is only the default, and
//! System Settings turns services such as File Sharing on through launchd's
//! own list of overrides, which only root can read. A port that launchd
//! holds shows the service is on.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use chibechi_core::{
    LaunchdDefinitions, LaunchdService, Protocol, TcpState, Value as Label, Volume,
};
use plist::stream::{Event, Reader};
use plist::{Dictionary, Value};

use super::processes::volume_of;

/// The folders launchd loads every user's service definitions from, and
/// whether macOS ships the definitions in each. A definition ships with
/// macOS only when it is also on the sealed, read-only system volume, which
/// only macOS can write to.
const FOLDERS: [(&str, bool); 4] = [
    ("/System/Library/LaunchDaemons", true),
    ("/System/Library/LaunchAgents", true),
    ("/Library/LaunchDaemons", false),
    ("/Library/LaunchAgents", false),
];

/// The folder of the user's own definitions, in their home folder. Any App
/// the user runs can add one.
const USER_FOLDER: &str = "Library/LaunchAgents";

/// The list of port names, such as "microsoft-ds" for 445.
const PORT_NAMES_FILE: &str = "/etc/services";

/// The largest definition ChiBeChi reads. The biggest file in the folders
/// on macOS 27.3 is 278 KB (memory settings, with no socket); a service
/// definition has a few kilobytes.
const MAX_DEFINITION_BYTES: u64 = 1024 * 1024;

/// The largest port name list ChiBeChi reads. macOS 27.3's is 678 KB.
const MAX_PORT_NAMES_BYTES: u64 = 4 * 1024 * 1024;

/// The most definitions ChiBeChi reads from one folder. macOS 27.3 has
/// about 450 in the biggest.
const MAX_FILES_PER_FOLDER: usize = 4096;

/// The longest label ChiBeChi shows.
const MAX_LABEL_CHARS: usize = 128;

/// The most values, keys and collection ends ChiBeChi parses in one file.
/// The biggest file on macOS 27.3 has about 17,000.
const MAX_EVENTS: usize = 100_000;

/// The most text and data bytes ChiBeChi parses in one file. A binary
/// property list can name one big string many times, so this can pass the
/// file size; the biggest file on macOS 27.3 holds less than 500 KB.
const MAX_DECODED_BYTES: usize = 4 * 1024 * 1024;

/// The deepest nesting of arrays and dictionaries ChiBeChi parses. A
/// definition on macOS 27.3 nests a few levels deep.
const MAX_DEPTH: usize = 32;

const TCP: Protocol = Protocol::Tcp(TcpState::Listen);

/// The reads of launchd's service definitions that run in the background,
/// so the main thread never waits for the files.
#[derive(Default)]
pub(super) struct DefinitionReads {
    /// The newest read, until its definitions are taken. An older read that
    /// has not ended is forgotten.
    newest: Option<Receiver<LaunchdDefinitions>>,
}

impl DefinitionReads {
    /// Starts a new read on its own thread.
    pub(super) fn start(&mut self) {
        let (sender, receiver) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("launchd definitions".into())
            .spawn(move || sender.send(read_definitions()));
        self.newest = spawned.is_ok().then_some(receiver);
    }

    /// The definitions of the newest read, once it has ended, and only once.
    pub(super) fn take_finished(&mut self) -> Option<LaunchdDefinitions> {
        let definitions = self.newest.as_ref()?.try_recv().ok()?;
        self.newest = None;
        Some(definitions)
    }
}

/// Every TCP and UDP port that a definition in [`FOLDERS`] or the user's
/// [`USER_FOLDER`] asks launchd to listen on, in folder and file name order,
/// and how many definitions could not be read.
fn read_definitions() -> LaunchdDefinitions {
    // /etc is a link to /private/etc.
    let port_names = fs::canonicalize(PORT_NAMES_FILE)
        .ok()
        .and_then(|path| read_limited(&path, MAX_PORT_NAMES_BYTES))
        .map(|(_, bytes)| port_names(&String::from_utf8_lossy(&bytes)))
        .unwrap_or_default();
    let mut definitions = LaunchdDefinitions::default();
    for (folder, in_macos_folder) in FOLDERS {
        read_folder(
            Path::new(folder),
            in_macos_folder,
            &port_names,
            &mut definitions,
        );
    }
    match std::env::var_os("HOME") {
        Some(home) => {
            let folder = PathBuf::from(home).join(USER_FOLDER);
            read_folder(&folder, false, &port_names, &mut definitions);
        }
        // The user's definitions are unknown.
        None => definitions.skipped += 1,
    }
    definitions
}

/// Adds the ports the definitions in `folder` ask for to `definitions`,
/// and counts each definition it cannot read. A folder that does not exist
/// holds no definition.
fn read_folder(
    folder: &Path,
    in_macos_folder: bool,
    port_names: &HashMap<(String, Protocol), u16>,
    definitions: &mut LaunchdDefinitions,
) {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(_) => {
            definitions.skipped += 1;
            return;
        }
    };
    let mut paths = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            definitions.skipped += 1;
            continue;
        };
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "plist")
        {
            if paths.len() == MAX_FILES_PER_FOLDER {
                definitions.skipped += 1;
                break;
            }
            paths.push(path);
        }
    }
    paths.sort();
    for path in paths {
        match read_definition(&path, in_macos_folder, port_names) {
            Some(services) => definitions.services.extend(services),
            None => definitions.skipped += 1,
        }
    }
}

/// The ports the definition at `path` asks for, or `None` when ChiBeChi
/// cannot read it.
fn read_definition(
    path: &Path,
    in_macos_folder: bool,
    port_names: &HashMap<(String, Protocol), u16>,
) -> Option<Vec<LaunchdService>> {
    // launchd follows a link, such as one from /System/Library into the
    // Safari cryptex, so ChiBeChi reads the file it leads to.
    let real_path = fs::canonicalize(path).ok()?;
    let (file, bytes) = read_limited(&real_path, MAX_DEFINITION_BYTES)?;
    // The same volume rule as for a System Process (#7), read from the open
    // file.
    let volume = volume_of(&file, &real_path.to_string_lossy());
    let ships_with_macos =
        in_macos_folder && matches!(volume, Label::Available(Volume::System | Volume::Cryptex));
    services_in(&bytes, ships_with_macos, port_names)
}

/// The regular file at `path`, open, and its bytes, or `None` when it is
/// not one, cannot be read or is bigger than `limit`. A link anywhere in
/// `path` is not followed, so the open file is the one at `path`, and a
/// FIFO or device never blocks the read.
fn read_limited(path: &Path, limit: u64) -> Option<(File, Vec<u8>)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK)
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

/// The ports the definition in `bytes` asks launchd to listen on, or `None`
/// when ChiBeChi cannot tell: the definition is damaged, passes a parse
/// limit, or asks for sockets under a label ChiBeChi cannot show.
fn services_in(
    bytes: &[u8],
    ships_with_macos: bool,
    port_names: &HashMap<(String, Protocol), u16>,
) -> Option<Vec<LaunchdService>> {
    let Value::Dictionary(definition) = parse_limited(bytes)? else {
        return None;
    };
    let Some(sockets) = definition.get("Sockets") else {
        return Some(Vec::new());
    };
    let sockets = sockets.as_dictionary()?;
    let label = definition
        .get("Label")
        .and_then(Value::as_string)
        .filter(|label| is_plain_label(label))?;
    // Each entry is one socket, or a list of them.
    let services = sockets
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
        .collect();
    Some(services)
}

/// The property list in `bytes`, or `None` when it is damaged or passes
/// [`MAX_EVENTS`], [`MAX_DECODED_BYTES`] or [`MAX_DEPTH`]. The parse stops
/// at the first value past a limit, so the objects a binary property list
/// shares never expand past it, and no nesting gets deep enough to use up
/// the stack when the value is dropped.
fn parse_limited(bytes: &[u8]) -> Option<Value> {
    let mut count = ParseCount::default();
    let mut within_limits = true;
    let events = Reader::new(Cursor::new(bytes)).map_while(|event| {
        within_limits = event.as_ref().map_or(true, |event| count.add(event));
        within_limits.then_some(event)
    });
    let value = Value::from_events(events).ok();
    value.filter(|_| within_limits)
}

/// What a property list parse has read so far.
#[derive(Default)]
struct ParseCount {
    events: usize,
    decoded_bytes: usize,
    depth: usize,
}

impl ParseCount {
    /// Counts `event`, and tells whether the parse is still within every
    /// limit.
    fn add(&mut self, event: &Event) -> bool {
        self.events += 1;
        match event {
            Event::StartArray(_) | Event::StartDictionary(_) => self.depth += 1,
            Event::EndCollection => self.depth = self.depth.saturating_sub(1),
            Event::String(text) => self.decoded_bytes += text.len(),
            Event::Data(data) => self.decoded_bytes += data.len(),
            _ => {}
        }
        self.events <= MAX_EVENTS
            && self.decoded_bytes <= MAX_DECODED_BYTES
            && self.depth <= MAX_DEPTH
    }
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
            .expect("a definition ChiBeChi can read")
            .into_iter()
            .map(|service| (service.label, service.port, service.protocol))
            .collect()
    }

    /// `definition` as a binary property list.
    fn binary(definition: &Value) -> Vec<u8> {
        let mut bytes = Vec::new();
        definition.to_writer_binary(&mut bytes).unwrap();
        bytes
    }

    /// A folder of its own for one test, empty.
    fn test_folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("chibechi-launchd-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        // The temporary folder is behind a link (/var to /private/var).
        fs::canonicalize(&folder).unwrap()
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
    fn a_damaged_or_strange_definition_cannot_be_read() {
        let sockets = "<key>s</key><dict><key>SockServiceName</key><string>ssh</string></dict>";
        for bytes in [
            b"Sockets but no property list".to_vec(),
            b"<plist><array><string>Sockets</string></array></plist>".to_vec(),
            definition("", sockets),
            definition("com.example.tool\u{202e}dbms", sockets),
            definition("com example tool", sockets),
            definition(&"a".repeat(MAX_LABEL_CHARS + 1), sockets),
        ] {
            assert_eq!(
                services_in(&bytes, true, &port_names(PORT_NAMES)),
                None,
                "{}",
                String::from_utf8_lossy(&bytes)
            );
        }
    }

    #[test]
    fn a_definition_with_no_sockets_asks_for_no_port() {
        let bytes = br#"<plist version="1.0"><dict>
<key>Label</key><string>com.example.no-sockets</string>
</dict></plist>"#;

        assert_eq!(ports_of(bytes), []);
    }

    #[test]
    fn a_binary_definition_reads_like_an_xml_one() {
        let xml = definition(
            "com.openssh.sshd",
            "<key>Listeners</key><dict><key>SockServiceName</key><string>ssh</string></dict>",
        );
        let binary = binary(&Value::from_reader(Cursor::new(&xml)).unwrap());

        assert_eq!(ports_of(&binary), [("com.openssh.sshd".into(), 22, TCP)]);
    }

    #[test]
    fn a_binary_definition_that_names_one_big_string_many_times_is_not_parsed() {
        // The writer stores the string once: each copy is a 1-byte reference.
        let big = Value::String("x".repeat(64 * 1024));
        let with_copies = |copies: usize| {
            let xml = definition(
                "com.example.tool",
                "<key>s</key><dict><key>SockServiceName</key><string>ssh</string></dict>",
            );
            let mut value = Value::from_reader(Cursor::new(&xml)).unwrap();
            let dictionary = value.as_dictionary_mut().unwrap();
            dictionary.insert("Padding".into(), Value::Array(vec![big.clone(); copies]));
            binary(&value)
        };
        let names = port_names(PORT_NAMES);

        // 2 copies stay within the limits.
        assert!(services_in(&with_copies(2), true, &names).is_some());
        // 200 copies would expand to 12.5 MiB from a file of about 64 KiB.
        let bomb = with_copies(200);
        assert!(bomb.len() as u64 <= MAX_DEFINITION_BYTES);
        assert_eq!(services_in(&bomb, true, &names), None);
    }

    #[test]
    fn a_deeply_nested_definition_is_not_parsed_and_never_uses_up_the_stack() {
        let nested = |depth: usize| {
            format!(
                "<plist version=\"1.0\">{}{}</plist>",
                "<array>".repeat(depth),
                "</array>".repeat(depth)
            )
            .into_bytes()
        };

        assert!(parse_limited(&nested(MAX_DEPTH)).is_some());
        assert_eq!(parse_limited(&nested(MAX_DEPTH + 1)), None);
        // Within the size limit, and far deeper than a stack can recurse.
        let deep = nested(50_000);
        assert!(deep.len() as u64 <= MAX_DEFINITION_BYTES);
        assert_eq!(parse_limited(&deep), None);
    }

    #[test]
    fn a_folder_counts_each_definition_it_cannot_read() {
        let folder = test_folder("count");
        let sshd = definition(
            "com.openssh.sshd",
            "<key>Listeners</key><dict><key>SockServiceName</key><string>ssh</string></dict>",
        );
        fs::write(folder.join("good.plist"), &sshd).unwrap();
        fs::write(folder.join("damaged.plist"), b"<plist><dict>").unwrap();
        // launchd follows a link, so ChiBeChi does too.
        std::os::unix::fs::symlink(folder.join("good.plist"), folder.join("link.plist")).unwrap();
        std::os::unix::fs::symlink(folder.join("gone"), folder.join("dangling.plist")).unwrap();
        // Not a definition: launchd reads only .plist files.
        fs::write(folder.join("notes.txt"), b"x").unwrap();
        let mut definitions = LaunchdDefinitions::default();

        // Even in a macOS folder, a file outside the system volume and the
        // cryptexes of macOS does not ship with it.
        read_folder(&folder, true, &port_names(PORT_NAMES), &mut definitions);
        read_folder(
            &folder.join("missing"),
            true,
            &port_names(PORT_NAMES),
            &mut definitions,
        );

        assert_eq!(definitions.services.len(), 2);
        assert!(
            definitions
                .services
                .iter()
                .all(|service| !service.ships_with_macos)
        );
        // damaged.plist and dangling.plist.
        assert_eq!(definitions.skipped, 2);
        assert!(!definitions.is_complete());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_a_regular_file_within_the_limit_is_read() {
        let folder = test_folder("files");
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
