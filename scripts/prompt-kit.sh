#!/bin/bash
# Records how real shell prompts look in a terminal, as raw bytes, for offline tests.
# See crates/seyal-term/tests/prompts/README.md.
#
#   scripts/prompt-kit.sh fetch     download the pinned third-party prompts into target/prompt-kit
#   scripts/prompt-kit.sh record    record every combination into crates/seyal-term/tests/prompts
#   scripts/prompt-kit.sh verify    record twice elsewhere; check identical bytes, no personal
#                                   data, and every file under 64 KiB
#   scripts/prompt-kit.sh all       fetch, then record (default)
#
# Everything runs inside target/prompt-kit: HOME, ZDOTDIR and the XDG folders of every shell are
# there, the environment is empty apart from what the recorder names (env -i equivalent), and
# nothing is installed on the system. Downloads come from the official GitHub repositories only,
# at a pinned commit (checked) or, for the release binary, a pinned version with its published
# checksum. Nothing downloaded is piped into a shell or run as an installer or updater.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
T=$ROOT/target/prompt-kit
OUT=$ROOT/crates/seyal-term/tests/prompts
SHELL_SRC=$ROOT/crates/seyal-core/src/shell

P10K_TAG=v1.21.0
P10K_COMMIT=50a35cc8d9f1488d18fb8aea6cddcfc31189cc9f
OMZ_COMMIT=632ed7fc4db05c69070e0aae261a16c0401ce89a # the project publishes no tags
STARSHIP_TAG=v1.28.1
STARSHIP_COMMIT=0403b337f33fd8c73a4528ff58fb1f2b2ebaa02b

fetch_repo() { # repo dir commit
    if [ -e "$2/.git" ] && [ "$(git -C "$2" rev-parse HEAD 2>/dev/null)" = "$3" ]; then return 0; fi
    rm -rf "$2"
    mkdir -p "$2"
    git -C "$2" init -q
    git -C "$2" fetch -q --depth 1 "https://github.com/$1.git" "$3"
    git -C "$2" -c advice.detachedHead=false checkout -q FETCH_HEAD
    [ "$(git -C "$2" rev-parse HEAD)" = "$3" ] || { echo "commit mismatch for $1" >&2; exit 1; }
}

fetch() {
    mkdir -p "$T/src" "$T/bin"
    fetch_repo romkatv/powerlevel10k "$T/src/p10k" "$P10K_COMMIT"
    fetch_repo ohmyzsh/ohmyzsh "$T/src/ohmyzsh" "$OMZ_COMMIT"
    if [ ! -x "$T/bin/starship" ]; then
        case "$(uname -s)-$(uname -m)" in
        Darwin-arm64) asset=starship-aarch64-apple-darwin.tar.gz ;;
        Darwin-x86_64) asset=starship-x86_64-apple-darwin.tar.gz ;;
        Linux-x86_64) asset=starship-x86_64-unknown-linux-musl.tar.gz ;;
        Linux-aarch64) asset=starship-aarch64-unknown-linux-musl.tar.gz ;;
        *) echo "no starship release binary known for this platform" >&2; exit 1 ;;
        esac
        d=$T/dl
        rm -rf "$d"; mkdir -p "$d"
        base=https://github.com/starship/starship/releases/download/$STARSHIP_TAG
        curl -fsSL -o "$d/$asset" "$base/$asset"
        curl -fsSL -o "$d/$asset.sha256" "$base/$asset.sha256"
        want=$(tr -d ' \n' <"$d/$asset.sha256" | cut -c1-64)
        got=$(shasum -a 256 "$d/$asset" | cut -c1-64)
        [ "$want" = "$got" ] || { echo "starship checksum mismatch" >&2; exit 1; }
        tar -xzf "$d/$asset" -C "$T/bin" starship
        rm -rf "$d"
    fi
    echo "pinned: powerlevel10k $P10K_TAG ($P10K_COMMIT)"
    echo "pinned: ohmyzsh $OMZ_COMMIT"
    echo "pinned: starship $STARSHIP_TAG ($STARSHIP_COMMIT): $("$T/bin/starship" --version | head -1)"
}

# --- per-combination configuration (all original, written into the throwaway home) -------------

# zsh start files: the user's ZDOTDIR is $H/zdot (Seyal's scripts run these first, like for a person).
zsh_common() { # H
    cat >"$1/zdot/.zshenv" <<'EOF'
HOST=localhost
USERNAME=person
HISTFILE=$HOME/.zsh_history
EOF
    cat >"$1/zdot/.zshrc" <<'EOF'
HOST=localhost
HISTFILE=$HOME/.zsh_history
EOF
}

bash_common() { # H
    cat >"$1/.bash_profile" <<'EOF'
HOSTNAME=localhost
HISTFILE=/dev/null
EOF
}

# name kind -> writes config; $3.. variant data
setup() { # H name
    H=$1 name=$2
    rm -rf "$H"
    mkdir -p "$H/shop" "$H/zdot" "$H/tmp" "$H/.cache" "$H/.config" "$H/.local/share" "$H/.local/state"
    case $name in
    zsh-plain-*) zsh_common "$H"
        case $name in
        *-one) echo "PROMPT='person@localhost %~ %# '" ;;
        *-two) printf '%s\n' "PROMPT=\$'person@localhost %~\\n%# '" ;;
        *-right) printf '%s\n' "PROMPT='person@localhost %~ %# '" "RPROMPT='[%? zsh]'" ;;
        esac >>"$H/zdot/.zshrc" ;;
    bash-plain-*) bash_common "$H"
        case $name in
        *-one) echo "PS1='person@localhost \\w \\\$ '" ;;
        *-two) echo "PS1='person@localhost \\w\\n\\\$ '" ;;
        # bash has no right prompt: the usual trick saves the cursor, prints at the right edge and restores it.
        *-right) echo "PS1='\\[\\e7\\e[999C\\e[6D[bash]\\e8\\]person@localhost \\w \\\$ '" ;;
        esac >>"$H/.bash_profile" ;;
    ohmyzsh-*) zsh_common "$H"
        theme=robbyrussell
        case $name in *-two) theme=frontcube ;; *-right) theme=wezm ;; esac
        cat >>"$H/zdot/.zshrc" <<EOF
export ZSH=$T/src/ohmyzsh
export ZSH_CACHE_DIR=$H/.cache/omz
export ZSH_COMPDUMP=$H/.cache/zcompdump
ZSH_THEME=$theme
DISABLE_AUTO_UPDATE=true
DISABLE_UPDATE_PROMPT=true
zstyle ':omz:update' mode disabled
plugins=()
source \$ZSH/oh-my-zsh.sh
# the library sets its window title from the real user and host: name a neutral one
ZSH_THEME_TERM_TITLE_IDLE='person@localhost:%~'
EOF
        ;;
    p10k-*) zsh_common "$H"
        left='dir prompt_char' right=''
        trans=off
        case $name in
        *-two) left='dir newline prompt_char' ;;
        *-right) right='status' ;;
        *-transient) right='status'; trans=always ;;
        esac
        cat >>"$H/zdot/.zshrc" <<EOF
typeset -g POWERLEVEL9K_MODE=nerdfont-v3
typeset -g POWERLEVEL9K_INSTANT_PROMPT=off
typeset -g POWERLEVEL9K_DISABLE_GITSTATUS=true
typeset -g POWERLEVEL9K_DISABLE_CONFIGURATION_WIZARD=true
typeset -g POWERLEVEL9K_LEFT_PROMPT_ELEMENTS=($left)
typeset -g POWERLEVEL9K_RIGHT_PROMPT_ELEMENTS=($right)
typeset -g POWERLEVEL9K_TRANSIENT_PROMPT=$trans
typeset -g POWERLEVEL9K_STATUS_OK=true
source $T/src/p10k/powerlevel10k.zsh-theme
EOF
        ;;
    starship-*)
        case $name in
        starship-zsh-*) zsh_common "$H"; echo 'eval "$(starship init zsh)"' >>"$H/zdot/.zshrc" ;;
        starship-bash-*) bash_common "$H"; echo 'eval "$(starship init bash)"' >>"$H/.bash_profile" ;;
        esac
        {
            echo 'add_newline = false'
            case $name in
            *-one) echo 'format = "$directory$character"' ;;
            *-two) echo 'format = "${env_var.KIT_USER}$directory$line_break$character"' ;;
            *-right) echo 'format = "$directory$character"'
                echo 'right_format = "$status$env_var"'
                printf '%s\n' '[status]' 'disabled = false' '[env_var.KIT_TAG]' 'format = "[$env_value]($style)"' ;;
            esac
            printf '%s\n' '[env_var.KIT_USER]' 'format = "[$env_value]($style) "'
        } >"$H/starship.toml" ;;
    esac
}

# --- the recorder ------------------------------------------------------------------------------

RECORDER=$(cat <<'PY'
import fcntl, os, pty, re, select, signal, struct, sys, termios, time

T, H, kind, cols, rows, out = sys.argv[1:7]
cols, rows = int(cols), int(rows)
E = {
    "HOME": H, "XDG_CONFIG_HOME": H + "/.config", "XDG_CACHE_HOME": H + "/.cache",
    "XDG_DATA_HOME": H + "/.local/share", "XDG_STATE_HOME": H + "/.local/state",
    "PATH": T + "/bin:/usr/bin:/bin", "TERM": "xterm-256color", "COLORTERM": "truecolor",
    "LANG": "en_US.UTF-8", "USER": "person", "LOGNAME": "person", "TMPDIR": H + "/tmp",
    "GIT_CEILING_DIRECTORIES": T, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1",
    "STARSHIP_CONFIG": H + "/starship.toml", "STARSHIP_CACHE": H + "/.cache/starship",
    "KIT_TAG": "shop", "KIT_USER": "person", "BASH_SILENCE_DEPRECATION_WARNING": "1", "SEYAL_SHELL_INTEGRATION": "1",
}
if kind == "zsh":
    E.update(SHELL="/bin/zsh", ZDOTDIR=T + "/seyal/zsh", SEYAL_USER_ZDOTDIR=H + "/zdot")
    prog, argv = "/bin/zsh", ["-zsh"]  # a leading dash: a login shell, like Seyal starts it
else:
    E["SHELL"] = "/bin/bash"
    prog, argv = "/bin/bash", ["bash", "--rcfile", T + "/seyal/bash/seyal-integration.bash", "-i"]

pid, fd = pty.fork()
if pid == 0:
    os.chdir(H + "/shop")
    os.execve(prog, argv, E)
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
os.kill(pid, signal.SIGWINCH)

buf = bytearray()
scan = 0

def pump(need=None, mark=0, quiet=0.35, limit=20.0):
    global scan
    t0 = last = time.time()
    while time.time() - t0 < limit:
        r, _, _ = select.select([fd], [], [], 0.05)
        if r:
            try:
                d = os.read(fd, 65536)
            except OSError:
                return False
            if not d:
                return False
            buf.extend(d)
            last = time.time()
            while True:  # a cursor position query: answer it, as a terminal does
                i = buf.find(b"\x1b[6n", scan)
                if i < 0:
                    break
                scan = i + 4
                os.write(fd, b"\x1b[1;1R")
        elif time.time() - last >= quiet and (need is None or need.search(bytes(buf), mark)):
            return True
    sys.stderr.write(repr(bytes(buf)[-600:]) + "\n")
    raise SystemExit("timeout waiting for the shell")

PROMPT = re.compile(rb"\x1b\]133;B\x07")
AFTER = re.compile(rb"\x1b\]133;D;\d+\x07")  # the command ended; then wait for the prompt to settle
pump(PROMPT)
SESSION = [
    ["echo hi"],
    ["seq 1 60"],
    ["false"],
    ["echo one \\", "two"],
    ["echo " + "x" * 150],
]
for lines in SESSION:
    mark = len(buf)
    for n, line in enumerate(lines):
        os.write(fd, line.encode() + b"\r")
        if n + 1 < len(lines):
            pump(None)  # the continuation prompt
    pump(AFTER, mark, quiet=0.6)
os.write(fd, b"exit\r")
try:
    pump(re.compile(rb"\A\Z"), len(buf) + 1, limit=5)
except SystemExit:
    pass
try:
    os.waitpid(pid, 0)
except ChildProcessError:
    pass
data = bytes(buf)
# Only the throwaway home is replaced (in Seyal's directory report, which is not drawn).
data = data.replace(H.encode(), b"/work")
data = data.replace(T.encode(), b"/work/kit")
open(out, "wb").write(data)
print(os.path.basename(out), len(data))
PY
)

NAMES="zsh-plain-one zsh-plain-two zsh-plain-right bash-plain-one bash-plain-two bash-plain-right
p10k-one p10k-two p10k-right p10k-transient
starship-zsh-one starship-zsh-two starship-zsh-right starship-bash-one starship-bash-two
ohmyzsh-one ohmyzsh-two ohmyzsh-right"

record_to() { # dir
    [ -x "$T/bin/starship" ] && [ -e "$T/src/p10k/.git" ] && [ -e "$T/src/ohmyzsh/.git" ] || { echo "run fetch first" >&2; exit 1; }
    mkdir -p "$1"
    rm -f "$1"/*.vt
    # Seyal's own shell integration scripts, under the names shell_integ.rs gives them.
    rm -rf "$T/seyal"; mkdir -p "$T/seyal/zsh" "$T/seyal/bash"
    cp "$SHELL_SRC/zshenv.zsh" "$T/seyal/zsh/.zshenv"
    cp "$SHELL_SRC/zprofile.zsh" "$T/seyal/zsh/.zprofile"
    cp "$SHELL_SRC/zshrc.zsh" "$T/seyal/zsh/.zshrc"
    cp "$SHELL_SRC/integration.zsh" "$T/seyal/zsh/seyal-integration.zsh"
    cp "$SHELL_SRC/integration.bash" "$T/seyal/bash/seyal-integration.bash"
    for name in $NAMES; do
        case $name in *bash*) kind=bash ;; *) kind=zsh ;; esac
        for size in 80x24 50x12; do
            H=$T/run/$name-$size/home
            setup "$H" "$name"
            python3 -I -c "$RECORDER" "$T" "$H" "$kind" "${size%x*}" "${size#*x}" "$1/$name-$size.vt" </dev/null
        done
    done
    command -v fish >/dev/null 2>&1 && echo "fish is installed, but this kit does not record it" || echo "not tested: fish"
}

verify() {
    record_to "$T/verify1" >/dev/null
    record_to "$T/verify2" >/dev/null
    diff -r "$T/verify1" "$T/verify2" && echo "identical: two recordings are byte for byte the same"
    diff -r "$T/verify1" "$OUT" >/dev/null 2>&1 || echo "note: recordings in the tree differ from a fresh run"
    bad=0
    for w in "$(id -un)" "$(hostname)" "$(hostname -s)" "$HOME" "$ROOT"; do
        [ "$w" = person ] && continue
        if grep -rFaiq -- "$w" "$T/verify1"; then echo "LEAK: $w"; bad=1; fi
    done
    find "$T/verify1" -name '*.vt' -size +63k | while read -r f; do echo "TOO BIG: $f"; done
    du -ck "$T"/verify1/*.vt | tail -1
    [ "$bad" = 0 ] && echo "no personal data found"
}

case ${1:-all} in
fetch) fetch ;;
record) record_to "$OUT" ;;
verify) verify ;;
all) fetch; record_to "$OUT" ;;
*) echo "usage: $0 fetch|record|verify|all" >&2; exit 2 ;;
esac
