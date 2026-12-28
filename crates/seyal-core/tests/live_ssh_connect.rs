//! Live ssh end to end: typed lines, saved hosts, remembered typed hosts, the reasons a pane's
//! `ssh` ended, Reconnect and the test steps, against REAL `sshd` processes this binary starts
//! itself: loopback only, a free port, throwaway keys and configuration under the test root,
//! logging in as the current user. The `ssh` of the runtime (`SEYAL_SSH`) is a wrapper that
//! writes its arguments down and adds `-F <private config>`; a typed line in a local shell names
//! its own private `-F`, so no run reads `~/.ssh`. Reported as skipped without `sshd`.
mod common;

use std::{
    io::{BufRead, BufReader},
    net::{TcpListener, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, OnceLock},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

// ------------------------------------------------------------------ the private sshd

fn sshd_program() -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/usr/sbin".into(), "/usr/local/sbin".into()])
        .map(|d| d.join("sshd"))
        .find(|p| p.is_file())
}

fn output(program: &str, args: &[&str]) -> String {
    let o = Command::new(program).args(args).output().unwrap();
    assert!(o.status.success(), "{program} {args:?}: {o:?}");
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn keygen(file: &Path) {
    output(
        "ssh-keygen",
        &[
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-f",
            file.to_str().unwrap(),
        ],
    );
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The directory of the `SEYAL_SSH` wrapper and of the configuration it names.
fn shim() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = common::unique_dir("shim");
        std::fs::create_dir_all(d.join("hosts.d")).unwrap();
        let real = output("sh", &["-c", "command -v ssh"]);
        let config = format!(
            "Include {0}/hosts.d/*.conf\nHost *\n  GlobalKnownHostsFile /dev/null\n  UserKnownHostsFile {0}/known_hosts_none\n  IdentityAgent none\n  IdentitiesOnly yes\n  IdentityFile {0}/no-key\n",
            d.display()
        );
        std::fs::write(d.join("config"), config).unwrap();
        let wrap = d.join("ssh");
        crate::common::write_program(&wrap, format!(
                "#!/bin/sh\nf=$(mktemp '{0}/run.XXXXXX')\nprintf '%s\\n' \"$@\" > \"$f\"\nmv \"$f\" \"$f.args\"\nexec '{real}' -F '{0}/config' \"$@\"\n",
                d.display()
            ));
        // Every test starts its sshd, which comes here, before it starts anything.
        common::use_ssh(&wrap);
        d
    })
}

/// The argument lists of the wrapper's runs that have `word` as a whole argument.
fn runs_with(word: &str) -> Vec<Vec<String>> {
    std::fs::read_dir(shim())
        .unwrap()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "args"))
        .map(|p| std::fs::read_to_string(p).unwrap())
        .map(|t| t.lines().map(String::from).collect::<Vec<_>>())
        .filter(|words| words.iter().any(|w| w == word))
        .collect()
}

/// One `sshd` of this test's own, ended with everything it started when dropped.
struct Sshd {
    name: String,
    dir: PathBuf,
    port: u16,
    user: String,
    /// What the far shell shows when it waits for a command.
    prompt: String,
    child: Option<Child>,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Sshd {
    fn start(name: &str) -> Option<Sshd> {
        let program = sshd_program()?;
        shim();
        let dir = common::unique_dir(&format!("sshd-{name}"));
        keygen(&dir.join("host_key"));
        keygen(&dir.join("id"));
        keygen(&dir.join("other"));
        std::fs::copy(dir.join("id.pub"), dir.join("authorized_keys")).unwrap();
        std::fs::create_dir_all(dir.join("home")).unwrap();
        // The far shell: a known prompt, and nothing written to the real home.
        let prompt = format!("remote-{name}$");
        let force = dir.join("force.sh");
        crate::common::write_program(
            &force,
            format!(
                "#!/bin/sh\nif [ -n \"$SSH_ORIGINAL_COMMAND\" ]; then exec /bin/sh -c \"$SSH_ORIGINAL_COMMAND\"; fi\nunset ENV\nHOME='{}' HISTFILE=/dev/null PS1='{prompt} ' exec /bin/sh -i\n",
                dir.join("home").display()
            ),
        );
        let mut s = Sshd {
            name: name.to_string(),
            port: 0,
            user: output("id", &["-un"]),
            prompt,
            child: None,
            dir,
        };
        // Another process may take the port between its choice and sshd's bind.
        for _ in 0..5 {
            s.port = free_port();
            if s.run(&program) {
                s.write_configs();
                return Some(s);
            }
        }
        panic!("sshd did not start: {}", s.log());
    }

    fn run(&mut self, program: &Path) -> bool {
        let d = self.dir.display();
        std::fs::write(
            self.dir.join("sshd_config"),
            format!(
                "Port {}\nListenAddress 127.0.0.1\nHostKey {d}/host_key\nAuthorizedKeysFile {d}/authorized_keys\nPidFile {d}/sshd.pid\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nPubkeyAuthentication yes\nPermitRootLogin yes\nPrintMotd no\nPrintLastLog no\nLogLevel VERBOSE\nForceCommand {d}/force.sh\n",
                self.port
            ),
        )
        .unwrap();
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("sshd.log"))
            .unwrap();
        let mut child = Command::new(program)
            .args(["-D", "-e", "-f"])
            .arg(self.dir.join("sshd_config"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if child.try_wait().unwrap().is_some() {
                return false;
            }
            let listening = format!("Server listening on 127.0.0.1 port {}.", self.port);
            if self.log().contains(&listening) {
                self.child = Some(child);
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = child.kill();
        let _ = child.wait();
        false
    }

    /// `config` (for a typed `-F`), the known-hosts files and the alias of this server.
    fn write_configs(&self) {
        let d = self.dir.display();
        let key = std::fs::read_to_string(self.dir.join("host_key.pub")).unwrap();
        let mut key = key.split_whitespace();
        let line = format!(
            "[127.0.0.1]:{} {} {}\n",
            self.port,
            key.next().unwrap(),
            key.next().unwrap()
        );
        std::fs::write(self.dir.join("known_hosts"), line).unwrap();
        std::fs::write(
            self.dir.join("config"),
            format!(
                "Host *\n  GlobalKnownHostsFile /dev/null\n  UserKnownHostsFile {d}/known_hosts\n  IdentityAgent none\n  IdentitiesOnly yes\n  IdentityFile {d}/no-key\n"
            ),
        )
        .unwrap();
        self.alias(&self.name, "127.0.0.1", self.port, "id", "known_hosts", "");
    }

    /// An ssh config alias the wrapper's configuration includes.
    fn alias(&self, alias: &str, host: &str, port: u16, key: &str, known_hosts: &str, extra: &str) {
        let d = self.dir.display();
        std::fs::write(
            shim().join(format!("hosts.d/{alias}.conf")),
            format!(
                "Host {alias}\n  HostName {host}\n  Port {port}\n  User {}\n  IdentityFile {d}/{key}\n  UserKnownHostsFile {d}/{known_hosts}\n{extra}",
                self.user
            ),
        )
        .unwrap();
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("sshd.log")).unwrap_or_default()
    }

    fn accepted(&self) -> usize {
        self.log().matches("Accepted publickey").count()
    }

    fn key(&self) -> String {
        self.dir.join("id").display().to_string()
    }

    /// The processes serving a connection: the listener's children.
    fn sessions(&self) -> Vec<u32> {
        self.child
            .as_ref()
            .map(|c| children_of(c.id()))
            .unwrap_or_default()
    }

    fn drop_connection(&self) {
        let sessions = self.sessions();
        let [connection] = sessions.as_slice() else {
            panic!("expected one connection in the private fixture: {sessions:?}");
        };
        // Snapshot the tree before its children can be reparented. The connection worker can
        // keep its socket open after the listener's direct child has been killed.
        for pid in process_tree(*connection) {
            kill(pid);
        }
    }

    fn stop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        for pid in process_tree(child.id()).into_iter().skip(1) {
            kill(pid);
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    /// The same port and `known_hosts`, with a host key nobody has seen.
    fn change_host_key(&mut self) {
        self.stop();
        std::fs::remove_file(self.dir.join("host_key")).unwrap();
        std::fs::remove_file(self.dir.join("host_key.pub")).unwrap();
        keygen(&self.dir.join("host_key"));
        let program = sshd_program().unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while !self.run(&program) {
            assert!(Instant::now() < end, "sshd did not restart: {}", self.log());
            thread::sleep(Duration::from_millis(100));
        }
    }
}

fn process_tree(root: u32) -> Vec<u32> {
    let mut pids = vec![root];
    let mut at = 0;
    while at < pids.len() {
        pids.extend(children_of(pids[at]));
        at += 1;
    }
    pids
}

fn children_of(parent: u32) -> Vec<u32> {
    // `ps` says this on Linux and macOS alike.
    let out = Command::new("ps")
        .args(["-A", "-o", "pid=", "-o", "ppid="])
        .output()
        .expect("ps runs");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let pid: u32 = words.next()?.parse().ok()?;
            (words.next()?.parse() == Ok(parent)).then_some(pid)
        })
        .collect()
}

fn kill(pid: u32) {
    let _ = Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .status();
}

macro_rules! need_sshd {
    ($name:expr) => {
        match Sshd::start($name) {
            Some(s) => s,
            None => {
                common::skipped("sshd is not installed: this live ssh test verified nothing");
                return;
            }
        }
    };
}

// ------------------------------------------------------------------ the runtime

fn rt(name: &str) -> (Arc<Runtime>, PathBuf) {
    shim();
    let d = common::unique_dir(&format!("rt-{name}"));
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn wait_until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn anchor(r: &Arc<Runtime>) -> String {
    ok(
        r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 600"]}),
    )["pane"]
        .as_str()
        .unwrap()
        .to_string()
}

fn text(r: &Arc<Runtime>, session: &str) -> String {
    ok(r, "session.read", json!({"session": session}))["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn wait_text(r: &Arc<Runtime>, session: &str, needle: &str) {
    let end = Instant::now() + Duration::from_secs(30);
    while !text(r, session).contains(needle) {
        assert!(
            Instant::now() < end,
            "no {needle:?} on the screen: {}",
            text(r, session)
        );
        thread::sleep(Duration::from_millis(50));
    }
}

fn type_line(r: &Arc<Runtime>, session: &str, line: &str) {
    ok(
        r,
        "session.type_text",
        json!({"session": session, "text": format!("{line}\n")}),
    );
}

fn add(r: &Arc<Runtime>, label: &str, host: &str) -> String {
    ok(r, "host.add", json!({"label": label, "host": host}))["host_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Opens the saved host beside `pane`; returns the new pane and session.
fn open_saved(r: &Arc<Runtime>, host: &str, pane: &str) -> (String, String) {
    let v = ok(
        r,
        "remote.open_session",
        json!({"host_id": host, "pane": pane, "placement": "split"}),
    );
    (
        v["pane"].as_str().unwrap().into(),
        v["session"].as_str().unwrap().into(),
    )
}

fn saved_host(r: &Arc<Runtime>, id: &str) -> Value {
    ok(r, "host.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["id"] == id || h["host_id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("host {id} is not listed"))
}

fn row(r: &Arc<Runtime>, pane: &str) -> Value {
    ok(r, "panel.state", json!({"processes": false}))["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == pane)
        .cloned()
        .unwrap_or_else(|| panic!("no row for {pane}"))
}

/// The host's `last_end.reason`, once there is one; the pane's row must say the same.
fn ended_reason(r: &Arc<Runtime>, host: &str, pane: &str, session: &str) -> String {
    let end = Instant::now() + Duration::from_secs(30);
    let last = loop {
        let last = saved_host(r, host)["last_end"].clone();
        if last.is_object() {
            break last;
        }
        assert!(Instant::now() < end, "no last_end: {}", text(r, session));
        thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(last["pane"], pane, "{last}");
    assert_eq!(last["session"], session, "{last}");
    let row = row(r, pane);
    assert_eq!(row["ended"]["reason"], last["reason"], "{row}");
    assert_eq!(
        ok(r, "session.read", json!({"session": session}))["exit_code"],
        255,
        "{}",
        text(r, session)
    );
    let reason = last["reason"].as_str().unwrap().to_owned();
    eprintln!("EVIDENCE {reason}: {}", text(r, session).trim());
    reason
}

/// Opens the saved alias and returns why its `ssh` ended.
fn fails_with(r: &Arc<Runtime>, alias: &str) -> String {
    let host = add(r, alias, alias);
    let from = anchor(r);
    let (pane, session) = open_saved(r, &host, &from);
    ended_reason(r, &host, &pane, &session)
}

// ------------------------------------------------------------------ typed lines

#[test]
fn open_typed_reaches_a_real_sshd_with_port_and_key() {
    let s = need_sshd!("typed");
    let (r, _d) = rt("typed");
    let from = anchor(&r);
    let words = [
        "-p".to_string(),
        s.port.to_string(),
        "-i".to_string(),
        s.key(),
        "-o".to_string(),
        format!("UserKnownHostsFile={}", s.dir.join("known_hosts").display()),
        format!("{}@127.0.0.1", s.user),
    ];
    let line = format!("ssh {}", words.join(" "));
    let opened = ok(
        &r,
        "remote.open_typed",
        json!({"text": line, "pane": from, "placement": "split"}),
    );
    let session = opened["session"].as_str().unwrap();
    wait_text(&r, session, &s.prompt);
    type_line(&r, session, "echo at-$((6*7)) $SSH_CONNECTION");
    wait_text(&r, session, "at-42 127.0.0.1 ");
    wait_text(&r, session, &format!("127.0.0.1 {}", s.port));
    assert_eq!(
        runs_with(&words[3]),
        [words.to_vec()],
        "exactly the words typed"
    );
    assert_eq!(s.accepted(), 1, "{}", s.log());
}

#[test]
fn open_typed_through_a_jump_host() {
    let jump = need_sshd!("jumpbox");
    let s = need_sshd!("behind");
    let (r, _d) = rt("jump");
    let from = anchor(&r);
    let line = format!(
        "ssh -J {} -p {} -i {} -o UserKnownHostsFile={} {}@127.0.0.1",
        jump.name,
        s.port,
        s.key(),
        s.dir.join("known_hosts").display(),
        s.user
    );
    let opened = ok(
        &r,
        "remote.open_typed",
        json!({"text": line, "pane": from, "placement": "split"}),
    );
    let session = opened["session"].as_str().unwrap();
    wait_text(&r, session, &s.prompt);
    assert_eq!(
        jump.accepted(),
        1,
        "the jump host signed us in: {}",
        jump.log()
    );
    assert_eq!(s.accepted(), 1, "{}", s.log());
    let runs = runs_with(&s.key());
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(format!("ssh {}", runs[0].join(" ")), line);
}

// ------------------------------------------------------------------ remembered typed hosts

fn typed_list(r: &Arc<Runtime>) -> Vec<Value> {
    ok(r, "host.typed_list", json!({}))["hosts"]
        .as_array()
        .unwrap()
        .clone()
}

/// A local shell pane in which `ssh` to `s` has been typed and has signed in.
fn typed_pane(r: &Arc<Runtime>, s: &Sshd) -> String {
    let v = ok(r, "pane.new", json!({"argv": ["/bin/sh", "-i"]}));
    let session = v["session"].as_str().unwrap().to_string();
    let line = format!(
        "ssh -F {} -p {} -i {} {}@127.0.0.1",
        s.dir.join("config").display(),
        s.port,
        s.key(),
        s.user
    );
    type_line(r, &session, &line);
    wait_text(r, &session, &s.prompt);
    session
}

/// The one test that waits out the real 30 seconds, for both sides of the rule: one `ssh` stays
/// and is remembered, one ends at ten seconds and is not.
#[test]
fn a_typed_ssh_in_a_pane_is_remembered_after_thirty_seconds_and_not_when_it_ends_at_ten() {
    let stays = need_sshd!("stays");
    let short = need_sshd!("short");
    let (r, d) = rt("remember");
    let long = typed_pane(&r, &stays);
    let brief = typed_pane(&r, &short);
    let started = Instant::now();
    let until = |secs| thread::sleep(Duration::from_secs(secs).saturating_sub(started.elapsed()));
    // Looked at while both run: neither is old enough.
    ok(&r, "panel.state", json!({}));
    assert!(typed_list(&r).is_empty());
    until(10);
    ok(&r, "panel.state", json!({}));
    type_line(&r, &brief, "exit");
    wait_until("the short ssh to end", 20, || {
        text(&r, &brief).contains("closed")
    });
    assert!(typed_list(&r).is_empty(), "not before 30 seconds");
    until(31);
    wait_until("the long ssh to be remembered", 20, || {
        ok(&r, "panel.state", json!({}));
        !typed_list(&r).is_empty()
    });
    let hosts = typed_list(&r);
    assert_eq!(hosts.len(), 1, "{hosts:?}");
    let h = &hosts[0];
    assert_eq!(h["host"], "127.0.0.1", "{h}");
    assert_eq!(h["user"], stays.user.as_str(), "{h}");
    assert_eq!(h["port"], stays.port, "{h}");
    assert_eq!(h["identity_file"], stays.key(), "{h}");
    assert_eq!(h["key_name"], "id", "{h}");
    assert!(text(&r, &long).contains(&stays.prompt), "still signed in");

    // The file holds the key's path and none of its bytes.
    let file = std::fs::read_to_string(d.join("ext/typed-hosts.json")).unwrap();
    assert!(file.contains(&stays.key()), "{file}");
    let key = std::fs::read_to_string(stays.key()).unwrap();
    let body: Vec<&str> = key.lines().filter(|l| !l.starts_with('-')).collect();
    assert!(body.len() > 2, "a private key was read");
    for part in body {
        assert!(!file.contains(part), "key bytes in the file");
    }
    assert!(!file.contains("PRIVATE KEY"), "{file}");
    eprintln!("EVIDENCE typed-hosts.json: {file}");
}

#[test]
fn reconnect_by_typed_id_uses_the_same_key_and_port() {
    let s = need_sshd!("again");
    let (r, d) = rt("again");
    // What the recorder writes (the test above checks that it does); seeded to skip its wait.
    let config = s.dir.join("config").display().to_string();
    std::fs::create_dir_all(d.join("seed/ext")).unwrap();
    common::restrict(&d.join("seed"));
    std::fs::write(
        d.join("seed/ext/typed-hosts.json"),
        json!({"version": 1, "hosts": [{"id": "t_00000000aaaa", "user": s.user,
            "host": "127.0.0.1", "port": s.port, "identity_file": s.key(),
            "config_file": config, "first_ms": 1, "last_ms": 1}]})
        .to_string(),
    )
    .unwrap();
    drop(r);
    let r = Runtime::with_state(Some(d.join("seed/layout.json")));
    let from = anchor(&r);
    let opened = ok(
        &r,
        "remote.open_typed",
        json!({"typed_id": "t_00000000aaaa", "pane": from, "placement": "split"}),
    );
    let session = opened["session"].as_str().unwrap();
    wait_text(&r, session, &s.prompt);
    type_line(&r, session, "echo to $SSH_CONNECTION");
    wait_text(&r, session, &format!("127.0.0.1 {}", s.port));
    let port = s.port.to_string();
    let key = s.key();
    assert_eq!(
        runs_with(&key),
        [[
            "-p",
            &port,
            "-l",
            &s.user,
            "-i",
            &key,
            "-F",
            &config,
            "--",
            "127.0.0.1"
        ]
        .map(String::from)
        .to_vec()]
    );
    assert_eq!(s.accepted(), 1, "{}", s.log());
}

// ------------------------------------------------------------------ why it ended

#[test]
fn a_wrong_port_is_refused() {
    let s = need_sshd!("refusing");
    let (r, _d) = rt("refused");
    s.alias(
        "wrongport",
        "127.0.0.1",
        free_port(),
        "id",
        "known_hosts",
        "",
    );
    assert_eq!(fails_with(&r, "wrongport"), "refused");
}

#[test]
fn an_unresolvable_name_is_name_not_found() {
    let s = need_sshd!("resolving");
    let name = "no-such-host.invalid";
    if (name, 22).to_socket_addrs().is_ok() {
        common::skipped("the resolver answers for names that do not exist: verified nothing");
        return;
    }
    let (r, _d) = rt("noname");
    s.alias("noname", name, 22, "id", "known_hosts", "");
    assert_eq!(fails_with(&r, "noname"), "name_not_found");
}

/// A loopback port that drops every new connection: a listener nobody accepts from whose queue is
/// full. (A documentation address is refused at once behind some sandboxes' networks.)
const BLACKHOLE: &str = "import socket,sys,time
s=socket.socket(); s.bind(('127.0.0.1',0)); s.listen(0)
c=socket.create_connection(s.getsockname())
print(s.getsockname()[1], flush=True)
time.sleep(120)
";

struct Hole(Child, u16);

impl Drop for Hole {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn blackhole() -> Option<Hole> {
    let child = Command::new("python3")
        .args(["-I", "-c", BLACKHOLE])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut hole = Hole(child, 0);
    let mut line = String::new();
    BufReader::new(hole.0.stdout.take()?)
        .read_line(&mut line)
        .ok()?;
    hole.1 = line.trim().parse().ok()?;
    let probe = TcpStream::connect_timeout(
        &format!("127.0.0.1:{}", hole.1).parse().ok()?,
        Duration::from_secs(1),
    );
    matches!(probe, Err(e) if e.kind() == std::io::ErrorKind::TimedOut).then_some(hole)
}

#[test]
fn a_blackholed_address_is_no_answer() {
    let s = need_sshd!("silent");
    let Some(hole) = blackhole() else {
        common::skipped("no way to make a port that drops connections here: verified nothing");
        return;
    };
    let (r, _d) = rt("blackhole");
    s.alias(
        "blackhole",
        "127.0.0.1",
        hole.1,
        "id",
        "known_hosts",
        "  ConnectTimeout 2\n",
    );
    assert_eq!(fails_with(&r, "blackhole"), "no_answer");
}

/// A machine that takes the connection and never speaks: ssh words this unlike the others.
#[test]
fn a_silent_server_is_no_answer() {
    let s = need_sshd!("mute");
    let mute = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (r, _d) = rt("mute");
    s.alias(
        "mute",
        "127.0.0.1",
        mute.local_addr().unwrap().port(),
        "id",
        "known_hosts",
        "  ConnectTimeout 2\n",
    );
    assert_eq!(fails_with(&r, "mute"), "no_answer");
}

#[test]
fn a_key_the_server_does_not_accept_is_sign_in_refused() {
    let s = need_sshd!("nokey");
    let (r, _d) = rt("nokey");
    s.alias("otherkey", "127.0.0.1", s.port, "other", "known_hosts", "");
    assert_eq!(fails_with(&r, "otherkey"), "sign_in_refused");
    assert_eq!(s.accepted(), 0, "{}", s.log());
}

#[test]
fn a_changed_host_key_is_reported_and_nothing_accepts_it() {
    let mut s = need_sshd!("changed");
    let (r, _d) = rt("changed");
    let host = add(&r, "changed", "changed");
    let from = anchor(&r);
    let (_, first) = open_saved(&r, &host, &from);
    wait_text(&r, &first, &s.prompt);
    type_line(&r, &first, "exit");
    wait_until("the first session to end", 20, || {
        ok(&r, "session.read", json!({"session": first}))["exited"] == true
    });
    let known = std::fs::read(s.dir.join("known_hosts")).unwrap();
    s.change_host_key();
    let from = anchor(&r);
    let (pane, session) = open_saved(&r, &host, &from);
    assert_eq!(ended_reason(&r, &host, &pane, &session), "host_key_changed");
    assert_eq!(std::fs::read(s.dir.join("known_hosts")).unwrap(), known);
    let runs = runs_with("changed");
    assert_eq!(runs.len(), 2, "one run per press, none after: {runs:?}");
    assert!(
        !runs
            .iter()
            .flatten()
            .any(|w| w.contains("StrictHostKeyChecking") || w.contains("UserKnownHostsFile")),
        "{runs:?}"
    );
}

#[test]
fn a_killed_server_session_is_dropped() {
    let s = need_sshd!("dropping");
    let (r, _d) = rt("dropping");
    let host = add(&r, "dropping", "dropping");
    let from = anchor(&r);
    let (pane, session) = open_saved(&r, &host, &from);
    wait_text(&r, &session, &s.prompt);
    s.drop_connection();
    assert_eq!(ended_reason(&r, &host, &pane, &session), "dropped");
}

#[test]
fn a_clean_logout_after_a_failed_command_shows_nothing() {
    let s = need_sshd!("clean");
    let (r, _d) = rt("clean");
    let host = add(&r, "clean", "clean");
    let from = anchor(&r);
    let (pane, session) = open_saved(&r, &host, &from);
    wait_text(&r, &session, &s.prompt);
    type_line(&r, &session, "false; exit");
    wait_until("the session to end", 20, || {
        ok(&r, "session.read", json!({"session": session}))["exited"] == true
    });
    assert_eq!(
        ok(&r, "session.read", json!({"session": session}))["exit_code"],
        1
    );
    // The watcher looks every 150 ms: many looks, none of which may report.
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end {
        assert!(saved_host(&r, &host)["last_end"].is_null());
        if let Some(row) = ok(&r, "panel.state", json!({"processes": false}))["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["pane"] == pane.as_str())
        {
            assert!(row["ended"].is_null(), "{row}");
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn while_ssh_asks_about_an_unknown_host_key_nothing_is_reported() {
    let s = need_sshd!("asking");
    let (r, _d) = rt("asking");
    std::fs::write(s.dir.join("known_hosts_empty"), "").unwrap();
    s.alias(
        "unknown",
        "127.0.0.1",
        s.port,
        "id",
        "known_hosts_empty",
        "",
    );
    let host = add(&r, "unknown", "unknown");
    let from = anchor(&r);
    let (pane, session) = open_saved(&r, &host, &from);
    wait_text(&r, &session, "Are you sure you want to continue connecting");
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end {
        assert!(saved_host(&r, &host)["last_end"].is_null());
        assert!(row(&r, &pane)["ended"].is_null());
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        ok(&r, "session.read", json!({"session": session}))["exited"],
        false
    );
    assert_eq!(
        std::fs::read_to_string(s.dir.join("known_hosts_empty")).unwrap(),
        "",
        "nothing answered the question"
    );
}

#[test]
fn reopen_session_reconnects_in_the_same_pane_and_keeps_the_old_output() {
    let s = need_sshd!("reopen");
    let (r, _d) = rt("reopen");
    let host = add(&r, "reopen", "reopen");
    let from = anchor(&r);
    let (pane, session) = open_saved(&r, &host, &from);
    wait_text(&r, &session, &s.prompt);
    type_line(&r, &session, "echo before-$((6*7))");
    wait_text(&r, &session, "before-42");
    s.drop_connection();
    assert_eq!(ended_reason(&r, &host, &pane, &session), "dropped");
    let again = ok(&r, "remote.reopen_session", json!({"pane": pane}));
    assert_eq!(again["pane"], pane.as_str(), "{again}");
    assert_eq!(again["host_id"], host.as_str(), "{again}");
    assert!(again["restored_lines"].as_u64().unwrap() > 0, "{again}");
    let fresh = again["session"].as_str().unwrap();
    assert_ne!(fresh, session);
    wait_text(&r, fresh, &s.prompt);
    let shown = text(&r, fresh);
    assert!(shown.contains("before-42"), "the old output: {shown}");
    type_line(&r, fresh, "echo after-$((6*7))");
    wait_text(&r, fresh, "after-42");
    eprintln!("EVIDENCE reopened:\n{}", text(&r, fresh).trim());
    assert_eq!(s.accepted(), 2, "{}", s.log());
}

#[test]
fn host_check_steps_against_the_private_sshd() {
    let s = need_sshd!("checked");
    let (r, _d) = rt("check");
    let states = |v: &Value| -> Vec<(String, String)> {
        v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["check"].as_str().unwrap().into(),
                    c["state"].as_str().unwrap().into(),
                )
            })
            .collect()
    };
    let good = add(&r, "checked", "checked");
    let v = ok(&r, "host.check", json!({"host_id": good}));
    eprintln!("EVIDENCE check ok: {v}");
    let got = states(&v);
    assert_eq!(
        got[..4],
        ["link", "host_trust", "authentication", "platform"]
            .map(|n| (n.to_string(), "ok".to_string())),
        "{v}"
    );
    s.alias("badkey", "127.0.0.1", s.port, "other", "known_hosts", "");
    let bad = add(&r, "badkey", "badkey");
    let v = ok(&r, "host.check", json!({"host_id": bad}));
    eprintln!("EVIDENCE check refused: {v}");
    let got = states(&v);
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(got[0].1, "ok", "{v}");
    assert_eq!(got[1].1, "ok", "{v}");
    assert_eq!(got[2], ("authentication".into(), "failed".into()), "{v}");
    assert_eq!(v["checks"][2]["code"], "auth_failed", "{v}");
    assert!(got[3..].iter().all(|(_, s)| s != "ok"), "{v}");
}
