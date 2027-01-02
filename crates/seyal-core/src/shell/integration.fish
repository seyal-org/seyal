# Core deletes the key file at the first report or when the shell ends.
if set -q SEYAL_COMMAND_KEY_FILE
    set -lu _seyal_command_key
    if test -f "$SEYAL_COMMAND_KEY_FILE"
        builtin read _seyal_command_key 2>/dev/null <"$SEYAL_COMMAND_KEY_FILE"
    end
    set -e SEYAL_COMMAND_KEY_FILE
    if status is-interactive; and isatty stdout; and set -q _seyal_command_key[1]
        function _seyal_result_prompt --inherit-variable _seyal_command_key --on-event fish_prompt
            set -q fish_trace[1]; and return
            builtin printf '\e]7503;%s;A\a' "$_seyal_command_key"
        end
        function _seyal_result_start --inherit-variable _seyal_command_key --on-event fish_preexec
            set -q fish_trace[1]; and return
            set -l encoded '!too_long'
            if test (string length -- "$argv[1]") -le 16384
                set encoded (string escape --style=url -- "$argv[1]")
                # One character for each URL-encoded byte, including UTF-8.
                if test (string length -- (string replace -ra -- '%[0-9A-Fa-f]{2}' x "$encoded")) -gt 16384
                    set encoded '!too_long'
                end
            end
            builtin printf '\e]7503;%s;C;%s\a' "$_seyal_command_key" "$encoded"
        end
        function _seyal_result_end --inherit-variable _seyal_command_key --on-event fish_postexec
            set -l code $status
            set -q fish_trace[1]; and return
            builtin printf '\e]7503;%s;D;%d\a' "$_seyal_command_key" $code
        end
    end
end
# Seyal shell integration for fish: prompt marks (OSC 133) and the directory (OSC 7).
# Loaded from vendor_conf.d; the prompt text is never changed. fish 4 and later report these
# marks themselves, so nothing is added there.
if set -q SEYAL_FISH_DATA_DIR
    # Take our directory back out of XDG_DATA_DIRS so children see what the user had.
    set -l keep
    for d in $XDG_DATA_DIRS
        test "$d" = "$SEYAL_FISH_DATA_DIR"; or set -a keep $d
    end
    if set -q SEYAL_FISH_XDG_UNSET
        set -e XDG_DATA_DIRS
    else
        set -gx XDG_DATA_DIRS (string join : $keep)
    end
    set -e SEYAL_FISH_DATA_DIR SEYAL_FISH_XDG_UNSET
end
# fish 4 switches a keyboard protocol on at each prompt and then reads Shift+Return as a newline.
# Seyal's Shift+Return and Control+Return are a plain Return at a prompt, so they submit the line.
# The bindings are presets, the lowest priority: a person's own `bind` for these keys wins. They are
# made at the first prompt, after fish has set up its own presets.
if status is-interactive; and isatty stdout; and test (string match -r '^\d+' -- $version) -ge 4
    function _seyal_return_keys --on-event fish_prompt
        for mode in default insert
            bind --preset -M $mode shift-enter execute
            bind --preset -M $mode ctrl-enter execute
        end
        functions -e _seyal_return_keys
    end
end
# A Kubernetes pane: say whether KUBECONFIG still starts with the pane's own file, at each
# prompt and whenever it changes. fish 4 marks prompts itself but does not report this.
if status is-interactive; and isatty stdout; and set -q SEYAL_KUBE_FRONT
    function _seyal_kube --on-event fish_prompt --on-variable KUBECONFIG
        set -l first (string split -m1 : -- "$KUBECONFIG")[1]
        if test "$first" = "$SEYAL_KUBE_FRONT"
            printf '\e]7502;kube;1\a'
        else
            printf '\e]7502;kube;0\a'
        end
    end
end
if status is-interactive; and isatty stdout; and test (string match -r '^\d+' -- $version) -lt 4; and not set -q _SEYAL_INTEG
    set -g _SEYAL_INTEG 1
    set -g _seyal_ran 0
    function _seyal_cwd --on-variable PWD
        printf '\e]7;file://%s%s\a' (hostname) (string escape --style=url -- $PWD | string replace -a '%2F' '/')
    end
    function _seyal_prompt --on-event fish_prompt
        _seyal_cwd
        printf '\e]133;A\a'
    end
    function _seyal_preexec --on-event fish_preexec
        set -g _seyal_ran 1
        printf '\e]133;C\a'
    end
    function _seyal_postexec --on-event fish_postexec
        set -l code $status
        if test $_seyal_ran = 1
            printf '\e]133;D;%d\a' $code
            set -g _seyal_ran 0
        end
    end
end
