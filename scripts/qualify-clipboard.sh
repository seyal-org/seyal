#!/bin/sh
# Clipboard qualification over real transports (#293, #148, #146, #33).
# Runs the ignored `clipboard_transports` test against: this machine, an sshd in a disposable
# container (Docker, for example OrbStack), and a disposable pod (kubectl, for example OrbStack's
# Kubernetes). A transport whose tool is not usable is named and left out, never counted as run.
# Everything it creates (container, pod, key) is removed on exit. The far side only ever receives
# the one printf the test sends; the test also records that for a plain ssh session.
set -eu
cd "$(dirname "$0")/.."
work=$(mktemp -d "${TMPDIR:-/tmp}/seyal-clip.XXXXXX")
container="seyal-clip-sshd-$$"
pod="seyal-clip-$$"
cleanup() {
    docker rm -f "$container" >/dev/null 2>&1 || true
    kubectl delete pod "$pod" --now --wait=false >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT INT TERM

transports='local=sh -c'

if timeout 30 docker info >/dev/null 2>&1; then
    ssh-keygen -q -t ed25519 -N '' -f "$work/key"
    docker run -d --name "$container" -p 127.0.0.1::22 -e PUB="$(cat "$work/key.pub")" ubuntu:24.04 sh -c \
        'apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq openssh-server >/dev/null && mkdir -p /run/sshd /root/.ssh && printf "%s\n" "$PUB" > /root/.ssh/authorized_keys && ssh-keygen -A && exec /usr/sbin/sshd -D -e' >/dev/null
    port=$(docker port "$container" 22/tcp | sed 's/.*://' | head -n 1)
    ssh_opts="-F /dev/null -o StrictHostKeyChecking=no -o UserKnownHostsFile=$work/known -o BatchMode=yes -i $work/key -p $port"
    n=0
    # shellcheck disable=SC2086
    until ssh $ssh_opts root@127.0.0.1 true 2>/dev/null; do
        n=$((n + 1))
        [ "$n" -lt 90 ] || { echo "qualify-clipboard: the sshd container never came up" >&2; exit 1; }
        sleep 2
    done
    transports="$transports
ssh-container=ssh $ssh_opts root@127.0.0.1"
else
    echo "qualify-clipboard: SKIPPED ssh-container (docker is not usable)" >&2
fi

if timeout 30 kubectl get nodes >/dev/null 2>&1; then
    kubectl run "$pod" --image=busybox --restart=Never -- sleep 600 >/dev/null
    kubectl wait --for=condition=Ready "pod/$pod" --timeout=180s >/dev/null
    transports="$transports
kubernetes-pod=kubectl exec $pod -- sh -c"
else
    echo "qualify-clipboard: SKIPPED kubernetes-pod (no usable cluster)" >&2
fi

export SEYAL_CLIPBOARD_TRANSPORTS="$transports"
echo "qualify-clipboard: transports:"
printf '%s\n' "$transports" | sed 's/=.*//; s/^/  /'
sh scripts/test.sh -p seyal-core --test clipboard_transports -- --ignored --nocapture
