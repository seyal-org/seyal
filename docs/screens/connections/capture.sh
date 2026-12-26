#!/bin/sh
# Pane context badges (CONN-008), upload and download (CONN-013), at 1280x720 logical pixels and
# scale 3. Run from anywhere after `cargo build --release -p seyal-term`. The Quick Connect and
# Connections view scenes are capture-cx.sh's.
# A private HOME, and an `ssh` stub for the panes the scenes open: the fixture hosts are never
# contacted.
set -eu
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
cat > "$work/ssh" <<'STUB'
#!/bin/sh
case " $* " in
  *" -tt "*) echo "(scene stub: no ssh runs)"; exec sleep 600 ;;
  *is-active*) exit 3 ;;
esac
exit 0
STUB
chmod +x "$work/ssh"
export SEYAL_SSH="$work/ssh"
# The kubectl stand-in prints three synthetic contexts (names only). The current context is the
# one a pane's front file selects, else dev. No kubeconfig of the capturing machine is read, and
# no cluster exists. `k9s` is a copy of sleep: a program with a Kubernetes tool's name to stand in
# front of a pane.
mkdir -p "$work/bin"
cat > "$work/bin/kubectl" <<'STUB'
#!/bin/sh
first="${KUBECONFIG%%:*}"
current=dev
case "$first" in
  */pane-*.json) current=$(sed -n 's/.*"current-context" *: *"\([^"]*\)".*/\1/p' "$first") ;;
esac
case "$*" in
  "config current-context") echo "$current (scene stub)"; exit 0 ;;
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
# macOS stops a copied system program unless the copy is signed again (ad hoc, this file only).
if command -v codesign >/dev/null 2>&1; then codesign -f -s - "$work/bin/k9s" 2>/dev/null || true; fi
unset KUBECONFIG
cd "$root"
echo "== transfer"
"$term" --snapshot "$work/last.png" --size 1280x720 --scale 3 \
  --script "docs/screens/connections/transfer.json"
# The pane badges need the stand-ins on PATH and a private state directory: a pane's kubeconfig
# front file is kept on disk.
echo "== kubernetes-panes"
mkdir -p "$work/state-kubernetes-panes"
(
  export PATH="$work/bin:$PATH" KUBECONFIG="$work/kube/config"
  # A pane's login shell rebuilds PATH from the system's list, which would put an installed
  # kubectl or k9s first: its startup file puts the stand-ins back in front.
  printf "PS1='seyal\$ '\nPATH='%s':\"\$PATH\"\n" "$work/bin" > "$HOME/.profile"
  SEYAL_SNAPSHOT_STATE="$work/state-kubernetes-panes" "$term" --snapshot "$work/last.png" \
    --size 1280x720 --scale 3 --script "docs/screens/connections/kubernetes-panes.json"
)
