#!/bin/sh
# Quick Connect and Connections view scenes (cx/*.json), with the stubs of capture.sh: a private
# HOME, an `ssh` stub (SEYAL_SSH), throwaway keys in a private agent and a `kubectl` stub.
# Run from anywhere after `cargo build --release -p seyal-term`:
#   capture-cx.sh [--light] [--size WxH] [name...]      (no name: every cx/*.json)
# 1280x720 logical pixels and scale 3 unless --size says otherwise (the cx-* scenes have their
# own sizes). Each scene writes the PNG
# its snapshot step names; --light captures the same steps in the light appearance, so point
# the output somewhere else first if both are to be kept.
set -eu
light=0
size=1280x720
names=""
while [ $# -gt 0 ]; do
  case "$1" in
    --light) light=1 ;;
    --size) size="$2"; shift ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) names="$names $1" ;;
  esac
  shift
done
root=$(cd "$(dirname "$0")/../../.." && pwd)
term="${SEYAL_TERM:-$root/target/release/seyal-term}"
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home"
export HOME="$work/home"
printf "PS1='seyal\$ '\n" > "$HOME/.profile"
export SHELL=/bin/sh ENV="$HOME/.profile"
unset SEYAL_CONFIG SEYAL_SOCKET XDG_CONFIG_HOME SEYAL_SNAPSHOT_FONT
# The ssh stand-in: a pane's login shell waits, one named command exits 3, anything else exits 0.
# It plays the local control connection a forward needs, answers `-G` for the first run's four
# aliases, and fails as an unreachable machine would for `gpu-box`. No host is contacted.
cat > "$work/ssh" <<'STUB'
#!/bin/sh
ctl=""; op=""; master=0; previous=""; last=""
for word in "$@"; do
  case "$previous:$word" in
    -o:ControlPath=*) ctl="${word#ControlPath=}" ;;
    -o:ControlMaster=yes) master=1 ;;
    -O:*) op="$word" ;;
  esac
  previous="$word"; last="$word"
done
case "$op" in
  check) [ -e "$ctl" ] && exit 0; exit 255 ;;
  exit) rm -f "$ctl"; exit 0 ;;
  forward|cancel) [ -e "$ctl" ] && exit 0; exit 255 ;;
esac
if [ "$master" = 1 ]; then : > "$ctl"; exit 0; fi
effective() { printf 'hostname %s\nuser %s\nport %s\n' "$1" "$2" "$3"; }
case " $* " in
  *" -G "*)
    case "$last" in
      bastion-eu) effective bastion.example.com me 22 ;;
      staging-web) effective web.staging.example.com deploy 22; echo "proxyjump bastion-eu" ;;
      nas-home) effective 10.0.0.20 admin 22 ;;
      build-runner-1) effective build-1.example.com ci 2222 ;;
      old-nas) echo "scene stub: an entry ssh cannot read" >&2; exit 255 ;;
      *) effective "$last" me 22 ;;
    esac
    exit 0 ;;
esac
# A scene may say what Test Connection's one command does (cx/<name>.sshcheck).
case " $* " in
  *uname*) [ -f "${0%/*}/sshcheck" ] && . "${0%/*}/sshcheck" ;;
esac
# An ssh a person typed has no -tt; a scene that opens one says what it does (cx/<name>.sshtyped).
[ -f "${0%/*}/sshtyped" ] && . "${0%/*}/sshtyped"
# A scene may say what its pane's ssh does (cx/<name>.sshrun, copied beside this stub).
case " $* " in
  *" -tt "*) [ -f "${0%/*}/sshrun" ] && . "${0%/*}/sshrun" ;;
esac
case " $* " in
  *gpu-box*) echo "ssh: connect to host gpu-box.example port 22: Operation timed out" >&2; exit 255 ;;
esac
case " $* " in
  *" -tt "*) echo "(scene stub: no ssh runs)"; exec sleep 600 ;;
  *is-active*) exit 3 ;;
esac
exit 0
STUB
chmod +x "$work/ssh"
export SEYAL_SSH="$work/ssh"
# The keys scene: throwaway keys made in the private HOME, one of them loaded into a private agent.
mkdir -p "$HOME/.ssh"
ssh-keygen -q -t ed25519 -N "" -C "" -f "$HOME/.ssh/id_ed25519"
ssh-keygen -q -t ed25519 -N "scene-only" -C "" -f "$HOME/.ssh/deploy_ed25519"
ssh-keygen -q -t rsa -b 3072 -N "" -C "" -f "$HOME/.ssh/legacy_rsa"
eval "$(ssh-agent -s -a "$work/agent.sock")" >/dev/null
trap 'kill "$SSH_AGENT_PID" 2>/dev/null; rm -rf "$work"' EXIT
ssh-add -q "$HOME/.ssh/id_ed25519" 2>/dev/null
# The kubectl stand-in prints three synthetic contexts (names only), and for `get pods` five
# synthetic pods whose ages are fixed offsets from now (5d, 3h, 12m, ...). The current context is
# the one a pane's front file selects, else dev. No kubeconfig of the capturing machine is read,
# and no cluster exists. `k9s` is a copy of sleep: a program with a Kubernetes tool's name to stand
# in front of a pane.
mkdir -p "$work/bin"
cat > "$work/bin/kubectl" <<'STUB'
#!/bin/sh
first="${KUBECONFIG%%:*}"
current=dev
case "$first" in
  */pane-*.json) current=$(sed -n 's/.*"current-context" *: *"\([^"]*\)".*/\1/p' "$first") ;;
esac
ago() { t=$(( $(date +%s) - $1 )); date -u -r "$t" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -d "@$t" +%Y-%m-%dT%H:%M:%SZ; }
case "$*" in
  "config current-context") echo "$current (scene stub)"; exit 0 ;;
  *" get pods "*)
    cat <<JSON
{"items":[
 {"metadata":{"name":"api-7d9f8b6c5d-x7k2p","creationTimestamp":"$(ago 433000)"},"spec":{"nodeName":"node-pool-a-1","containers":[{"name":"api"},{"name":"proxy"}]},
  "status":{"phase":"Running","containerStatuses":[{"ready":true,"restartCount":0,"state":{"running":{}}},{"ready":true,"restartCount":0,"state":{"running":{}}}]}},
 {"metadata":{"name":"worker-5c8d6f7b9-m2qzt","creationTimestamp":"$(ago 740)"},"spec":{"nodeName":"node-pool-a-2","containers":[{"name":"worker"}]},
  "status":{"phase":"Pending","containerStatuses":[{"ready":false,"restartCount":0,"state":{"waiting":{"reason":"ContainerCreating"}}}]}},
 {"metadata":{"name":"cache-0","creationTimestamp":"$(ago 11000)"},"spec":{"nodeName":"node-pool-b-1","containers":[{"name":"cache"}]},
  "status":{"phase":"Running","containerStatuses":[{"ready":false,"restartCount":14,"state":{"waiting":{"reason":"CrashLoopBackOff"}}}]}},
 {"metadata":{"name":"migrate-20261220-abcde","creationTimestamp":"$(ago 190000)"},"spec":{"nodeName":"node-pool-a-1","containers":[{"name":"migrate"}]},
  "status":{"phase":"Succeeded","containerStatuses":[{"ready":false,"restartCount":0,"state":{"terminated":{"reason":"Completed"}}}]}},
 {"metadata":{"name":"payments-reconciliation-batch-processor-6b7c9d8f5-wq4zk","creationTimestamp":"$(ago 90000)"},"spec":{"nodeName":"node-pool-b-2","containers":[{"name":"processor"}]},
  "status":{"phase":"Running","containerStatuses":[{"ready":true,"restartCount":1,"state":{"running":{}}}]}}]}
JSON
    exit 0 ;;
esac
cat <<JSON
{"kind":"Config","current-context":"$current","contexts":[
 {"name":"dev","context":{"cluster":"dev-cluster","user":"dev-user","namespace":"team-a"}},
 {"name":"staging","context":{"cluster":"staging-cluster","user":"staging-user"}},
 {"name":"prod","context":{"cluster":"prod-cluster","user":"prod-user","namespace":"payments"}}]}
JSON
STUB
chmod +x "$work/bin/kubectl"
cp /bin/sleep "$work/bin/k9s"
# A shell under the name `ssh`, for a scene that types ssh in a pane: it runs the file named after
# the destination, so the pane has a program called ssh in front and nothing is contacted.
mkdir -p "$HOME/typed"
cp /bin/sh "$HOME/typed/ssh"
if command -v codesign >/dev/null 2>&1; then codesign -f -s - "$HOME/typed/ssh" 2>/dev/null || true; fi
printf '%s\n' 'echo "Last login: Tue Dec 22 09:14"' 'printf "deploy@app:~\$ "' 'read _' \
  > "$HOME/deploy@10.0.4.40"
# macOS stops a copied system program unless the copy is signed again (ad hoc, this file only).
if command -v codesign >/dev/null 2>&1; then codesign -f -s - "$work/bin/k9s" 2>/dev/null || true; fi
unset KUBECONFIG
cd "$root"
if [ -z "$names" ]; then
  for file in docs/screens/connections/cx/*.json; do
    name=${file##*/}
    names="$names ${name%.json}"
  done
fi
for name in $names; do
  scene="docs/screens/connections/cx/$name.json"
  echo "== $name"
  script="$scene"
  if [ "$light" = 1 ]; then
    # The scene with the light appearance as its first step (the runner starts dark).
    script="$work/$name.json"
    {
      printf '[{"action":"settings.set","params":{"key":"ui.appearance","value":"light"}},'
      sed '1s/^[[:space:]]*\[//' "$scene"
    } > "$script"
  fi
  # A scene that names a file of the private HOME writes it as @HOME@.
  if grep -q '@HOME@' "$script"; then
    sed "s#@HOME@#$HOME#g" "$script" > "$work/$name.home.json"
    script="$work/$name.home.json"
  fi
  # Each scene has a private state directory and stubs first on PATH.
  mkdir -p "$work/state-$name"
  # A scene's own OpenSSH config and remembered typed host, in the private HOME and state.
  rm -f "$HOME/.ssh/config" "$work/sshrun" "$work/sshcheck" "$work/sshtyped" "$work/once"
  if [ -f "docs/screens/connections/cx/$name.sshcheck" ]; then
    cp "docs/screens/connections/cx/$name.sshcheck" "$work/sshcheck"
  fi
  if [ -f "docs/screens/connections/cx/$name.sshrun" ]; then
    cp "docs/screens/connections/cx/$name.sshrun" "$work/sshrun"
  fi
  if [ -f "docs/screens/connections/cx/$name.sshtyped" ]; then
    cp "docs/screens/connections/cx/$name.sshtyped" "$work/sshtyped"
  fi
  if [ -f "docs/screens/connections/cx/$name.ssh_config" ]; then
    cp "docs/screens/connections/cx/$name.ssh_config" "$HOME/.ssh/config"
  fi
  # A scene's own config file (environment labels of Kubernetes contexts).
  config=""
  if [ -f "docs/screens/connections/cx/$name.config.toml" ]; then
    config="$root/docs/screens/connections/cx/$name.config.toml"
  fi
  if [ -f "docs/screens/connections/cx/$name.typed" ]; then
    at=$(( ($(date +%s) - 1200) * 1000 ))
    mkdir -m 700 -p "$work/state-$name/ext"
    printf '{"version":1,"hosts":[{"id":"t_000000000001","user":"deploy","host":"10.0.4.40","identity_file":"%s","first_ms":%s,"last_ms":%s}]}' \
      "$HOME/.ssh/deploy_ed25519" "$at" "$at" > "$work/state-$name/ext/typed-hosts.json"
    chmod 600 "$work/state-$name/ext/typed-hosts.json"
  fi
  # A scene that names a file in the private HOME writes `@HOME@` for it.
  if grep -q '@HOME@' "$script"; then
    sed "s|@HOME@|$HOME|g" "$script" > "$work/$name.home.json"
    script="$work/$name.home.json"
  fi
  scene_size="$size"
  scene_scale=3
  case "$name" in
    *-narrow | *-440 | cx-440*) scene_size=440x720 ;;
    cx-980) scene_size=980x720 ;;
    # The Connections view at the size of its design, where it has all three columns; a
    # snapshot is at most 4096 pixels, so at scale 2.
    cx-*) if [ "$size" = 1280x720 ]; then scene_size=1488x846; scene_scale=2; fi ;;
  esac
  (
    export PATH="$work/bin:$PATH" KUBECONFIG="$work/kube/config"
    if [ -n "$config" ]; then export SEYAL_CONFIG="$config"; fi
    printf "PS1='seyal\$ '\nPATH='%s':\"\$PATH\"\n" "$work/bin" > "$HOME/.profile"
    SEYAL_SNAPSHOT_STATE="$work/state-$name" "$term" --snapshot "$work/last.png" \
      --size "$scene_size" --scale "$scene_scale" --script "$script"
  )
done
