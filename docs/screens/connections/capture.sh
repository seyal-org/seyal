#!/bin/sh
# Connections scenes: the popover (CONN-003: empty, many hosts, search, groups; CONN-010: keys;
# CONN-008, CONN-006 and CONN-009: Kubernetes contexts, recent activity and the pods view;
# CONN-012: agents; CONN-013: upload and download) and pane context badges (CONN-008), at 1280x720 logical pixels and scale 3. Run from anywhere after
# `cargo build --release -p seyal-term`.
# A private HOME, and an `ssh` stub for the panes the "many" scene opens to fill Recent: the
# fixture hosts are never contacted.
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
# macOS stops a copied system program unless the copy is signed again (ad hoc, this file only).
if command -v codesign >/dev/null 2>&1; then codesign -f -s - "$work/bin/k9s" 2>/dev/null || true; fi
unset KUBECONFIG
cd "$root"
for scene in empty many search groups keys agents transfer; do
  echo "== $scene"
  "$term" --snapshot "$work/last.png" --size 1280x720 --scale 3 \
    --script "docs/screens/connections/$scene.json"
done
# The Kubernetes scenes get the stand-ins on PATH, and they and the activity scene a private
# state directory each: a pane's kubeconfig front file and the record of remote activity are
# kept on disk.
for scene in kubernetes kubernetes-panes activity pods pods-actions pods-forward pods-namespace; do
  echo "== $scene"
  mkdir -p "$work/state-$scene"
  (
    case "$scene" in
      kubernetes*|pods*)
        export PATH="$work/bin:$PATH" KUBECONFIG="$work/kube/config"
        # A pane's login shell rebuilds PATH from the system's list, which would put an installed
        # kubectl or k9s first: its startup file puts the stand-ins back in front.
        printf "PS1='seyal\$ '\nPATH='%s':\"\$PATH\"\n" "$work/bin" > "$HOME/.profile"
        ;;
    esac
    SEYAL_SNAPSHOT_STATE="$work/state-$scene" "$term" --snapshot "$work/last.png" \
      --size 1280x720 --scale 3 --script "docs/screens/connections/$scene.json"
  )
done
