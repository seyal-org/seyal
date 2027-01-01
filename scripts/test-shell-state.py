#!/usr/bin/env python3
"""Compare real interactive shells with v1.0.0, with the same user startup and input."""
import difflib
import errno
import fcntl
import os
from pathlib import Path
import pty
import re
import select
import shutil
import struct
import subprocess
import tempfile
import termios
import time

ROOT = Path(__file__).resolve().parent.parent
SHELL_SRC = ROOT / "crates/seyal-core/src/shell"
RELEASE_FIXTURES = ROOT / "scripts/fixtures/shell-state/v1.0.0"
KEY = "a" * 48
PROMPT = b"p19> "
PRIVATE = re.compile(rb"\x1b\]7503;" + KEY.encode() + rb";[^\x07]*\x07")

SETUP = {
    "bash": r"""
PS1='p19> '
PS2='more> '
PS0='before> '
HISTFILE=/dev/null
HISTCONTROL=ignorespace
set +H
PROMPT_COMMAND='printf "hook-first:%s\n" "$?"; printf "hook-second:%s\n" "$?"'
REPLY=user-reply ret=user-ret
""",
    "zsh": r"""
PROMPT='p19> '
PS2='more> '
PROMPT_EOL_MARK='eol> '
HOST=seyal-shell-test
HISTFILE=/dev/null
HISTSIZE=200
setopt PROMPT_SP PROMPT_CR
bindkey -e
ret=user-ret
builtin typeset -ga preexec_functions chpwd_functions
precmd() {
    ret=$? probe_pipe="${(j:,:)pipestatus}" probe_stack="${(j:,:)funcstack}" probe_last="$_"
    print -r -- "hook-first:$ret pipe:$probe_pipe stack:$probe_stack last:$probe_last"
}
print_hook() { print -r -- 'hook-second'; }
precmd_functions=(print_hook)
""",
}

ROWS = (
    ("bash", "default", "unset PS0"),
    ("bash", "custom pre-execution prompt", ""),
    ("bash", "readonly continuation and strict options", "readonly PS2 HISTFILE; set -eu"),
    ("bash", "user DEBUG trap", r"""trap 'if [[ $BASH_COMMAND == :\ last-arg ]]; then printf "user-debug\n"; fi' DEBUG"""),

    ("zsh", "default", ""),
    ("zsh", "array REPLY", "typeset -a REPLY=(one two)"),
    ("zsh", "forcefloat and user trap", "setopt forcefloat; trap 'print user-usr1' USR1"),
    ("zsh", "readonly marker and strict options", "readonly PS2 PROMPT_EOL_MARK; set -eu"),
    ("zsh", "strict options without precmd hooks",
     "unfunction precmd; unset precmd_functions; set -eu"),
    ("zsh", "late named hook", "unsetopt PROMPT_SP; unfunction precmd"),
    ("zsh", "existing line-init widget",
     'line_init() { print -r -- "widget:${WIDGETFUNC-} stack:${(j:,:)funcstack}"; }; '
     'zle -N zle-line-init line_init'),
    ("zsh", "existing builtin line-init widget",
     "zmodload zsh/zleparameter; zle -A end-of-line zle-line-init"),
    ("zsh", "shadowed builtins", ""),
    *(
        ("zsh", option, f"setopt {option}")
        for option in ("KSH_ARRAYS", "SH_WORD_SPLIT", "GLOB_SUBST", "NO_UNSET", "ERR_EXIT",
                       "WARN_CREATE_GLOBAL")
    ),
    ("zsh", "XTRACE", "PS4='trace:%N> '; setopt XTRACE"),
    ("zsh", "combined options",
     "setopt KSH_ARRAYS SH_WORD_SPLIT GLOB_SUBST NO_UNSET ERR_EXIT WARN_CREATE_GLOBAL"),
    ("zsh", "combined options with XTRACE",
     "PS4='trace:%N> '; setopt KSH_ARRAYS SH_WORD_SPLIT GLOB_SUBST NO_UNSET ERR_EXIT WARN_CREATE_GLOBAL XTRACE"),
)
COMMON = (
    'false | true',
    r'false | true; printf "probe pipe:%s state:%s reply:%s ret:%s last:%s\n" '
    '"{pipe}" "$?" "${REPLY-}" "${ret-}" "$_"',
    r': last-arg; printf "probe underscore:%s\n" "$_"',
    r'printf "probe params:%s|%s|%s|%s|%s\n" "$-" "$PS2" "${PROMPT_EOL_MARK-}" "${PS0-}" "$PS1"',
    r'printf "probe continued:%s\n" ' + "\\",
    '  text',
    '(exit 7) && :',
    r'printf "probe after-error:%s ret:%s\n" "$?" "${ret-}"',
    'set -o',
    '{hooks}',
    'trap',
    '{history}',
    'exit',
)


def read_ready(fd, token):
    deadline = time.monotonic() + 12
    data = bytearray()
    while time.monotonic() < deadline:
        if token and token in data:
            return bytes(data)
        if not select.select([fd], [], [], max(0, deadline - time.monotonic()))[0]:
            break
        try:
            block = os.read(fd, 65536)
        except OSError as exc:
            if exc.errno != errno.EIO:
                raise
            block = b""
        if not block:
            if token:
                break
            return bytes(data)
        data.extend(block)
    raise AssertionError(f"waiting for {token!r}: {data[-1800:]!r}")


def session(shell, binary, path, scratch, name, setup, enrolled):
    home = scratch / "home"
    home.mkdir(exist_ok=True)
    # The release's encoder traces a fork for each escaped byte. Use a plain
    # pathname in the traced rows and exercise byte escaping in the other rows.
    directory = "plain" if "XTRACE" in setup else "a b[é]"
    (home / directory).mkdir(exist_ok=True)
    key_file = scratch / "key"
    key_file.write_text(KEY + "\n")
    env = {"HOME": str(home), "TERM": "dumb", "PATH": "/usr/bin:/bin", "LC_ALL": "C",
           "BASH_SILENCE_DEPRECATION_WARNING": "1"}
    if enrolled:
        env["SEYAL_COMMAND_KEY_FILE"] = str(key_file)
    startup = SETUP[shell] + setup + "\n"
    if shell == "bash":
        (home / ".bash_profile").write_text(startup)
        argv = [binary, "--rcfile", str(path), "-i"]
    else:
        if "KSH_ARRAYS" in setup:
            # The release drops every array hook after its first callback with
            # KSH_ARRAYS. Compare a profile with a named hook only.
            startup = startup.replace("precmd_functions=(print_hook)", "precmd_functions=(_seyal_mark)")
        if not enrolled:
            # Unset hook arrays make the release fail to load under nounset.
            startup = startup.replace("unset precmd_functions", "precmd_functions=()")
        if enrolled:
            startup = f"_seyal_command_key={KEY}\nunset SEYAL_COMMAND_KEY_FILE\n" + startup
            if name == "shadowed builtins":
                startup += r"""
function printf { builtin print 'unexpected printf function'; }
function emulate { builtin print 'unexpected emulate function'; }
function unsetopt { builtin print 'unexpected unsetopt function'; }
alias typeset='print unexpected typeset alias'
alias zle='print unexpected zle alias'
"""
        shutil.copyfile(path, home / "integration.zsh")
        # Use the launcher's local tracing scope for sourcing both versions.
        (home / ".zshrc").write_text(startup + """
() {
    { builtin setopt localoptions; builtin unsetopt xtrace; } 2>/dev/null
    builtin source ./integration.zsh
}
""")
        argv = [binary, "-i"]
        env["ZDOTDIR"] = str(home)

    substitutions = ({
        "{pipe}": "${PIPESTATUS[*]}", "{hooks}": "declare -p PROMPT_COMMAND",
        "{history}": "history",
    } if shell == "bash" else {
        "{pipe}": "${(j:,:)pipestatus}",
        "{hooks}": r'printf "probe hooks:%s\n" "${(j:,:)precmd_functions-}"',
        "{history}": "fc -ln 1",
    })
    commands = list(COMMON)
    for token, value in substitutions.items():
        commands = [line.replace(token, value) for line in commands]
    if "XTRACE" in setup:
        # Trace lines from concurrent pipeline processes can arrive in either
        # order. The untraced rows compare the full pipeline status.
        commands = [line.replace("false | true", "true") for line in commands]
    if shell == "zsh":
        commands = [line.replace("printf ", "builtin printf ") for line in commands]
        commands.insert(
            0, rf'builtin cd -- "{directory}"; builtin printf "directory reply:%s\n" "${{REPLY-}}"; builtin cd ..'
        )
        if name == "existing builtin line-init widget":
            commands.insert(0, r'builtin print -r -- "widget:${widgets[zle-line-init]}"')
    if "set -eu" in setup or "ERR_EXIT" in setup:
        commands.remove("(exit 7) && :")
        commands[-1] = "false"
    if "unsetopt PROMPT_SP" in setup:
        commands.insert(0, "precmd() { ret=$?; print -r -- late-hook:$ret; }")
    pid, fd = pty.fork()
    if not pid:
        os.chdir(home)
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 120, 0, 0))
        # Compare the shells' output before the tty can add a carriage return
        # at a different time during a prompt redraw.
        attrs = termios.tcgetattr(0)
        attrs[1] &= ~termios.ONLCR
        termios.tcsetattr(0, termios.TCSANOW, attrs)
        os.execve(binary, argv, env)
    reaped = False
    try:
        prompt_ready = b"\x1b[?2004h" if shell == "zsh" else PROMPT + b"\x1b]133;B\x07"
        data = read_ready(fd, prompt_ready)
        for index, line in enumerate(commands):
            next_token = (None if index == len(commands) - 1 else
                          b"more> " if shell == "bash" and line.endswith("\\") else prompt_ready)
            os.write(fd, line.encode() + b"\r")
            data += read_ready(fd, next_token)
        _, status = os.waitpid(pid, 0)
        reaped = True
        return data, os.waitstatus_to_exitcode(status)
    finally:
        os.close(fd)
        if not reaped:
            os.kill(pid, 9)
            os.waitpid(pid, 0)


def observable(data, release_trace=False):
    # The new private frames and zero-width ends are the only allowed wire additions.
    data = PRIVATE.sub(b"", data).replace(b"\x1b]133;B\x07", b"")
    if release_trace:
        # The release traces its own implementation. Keep user commands and hooks
        # in the comparison, and require the candidate to add no integration trace.
        data = re.sub(rb"trace:_seyal_\w+> [^\r\n]*\r*\n", b"", data)
    return data.decode("utf-8", errors="backslashreplace").splitlines(keepends=True)


def main():
    shells = {"bash": ["/bin/bash", shutil.which("bash")], "zsh": [shutil.which("zsh")]}
    if os.environ.get("SEYAL_TEST_BASH"):
        shells["bash"].append(os.environ["SEYAL_TEST_BASH"])
    failures = 0
    with tempfile.TemporaryDirectory(prefix="seyal-shell-state-") as tmp:
        scratch = Path(tmp)
        for shell in shells:
            baseline = RELEASE_FIXTURES / f"integration.{shell}"
            candidates = dict.fromkeys(str(Path(f).resolve()) for f in shells[shell] if f and Path(f).is_file())
            if not candidates:
                failures += 1
                print(f"{shell}: no binary")
            for binary in candidates:
                modern_bash = shell == "bash" and subprocess.run(
                    [binary, "--noprofile", "--norc", "-c",
                     "(( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) ))"],
                    check=False,
                ).returncode == 0
                for kind, name, setup in ROWS:
                    if kind != shell:
                        continue
                    label = f"{binary} / {name}"
                    try:
                        old, old_status = session(shell, binary, baseline, scratch, name, setup, False)
                        new, new_status = session(
                            shell, binary, SHELL_SRC / f"integration.{shell}", scratch, name, setup, True
                        )
                        expected, actual = observable(old, release_trace="XTRACE" in setup), observable(new)
                        assert old_status == new_status, (old_status, new_status)
                        if modern_bash and name == "default":
                            assert b";A;bash\x07" in new and b";B;7\x07" in new
                        assert expected == actual, "".join(difflib.unified_diff(
                            expected, actual, "v1.0.0", "enrolled"
                        ))
                    except AssertionError as exc:
                        failures += 1
                        print(f"FAIL {label}\n{exc}")
                    else:
                        print(f"PASS {label}")
    return bool(failures)


if __name__ == "__main__":
    raise SystemExit(main())
