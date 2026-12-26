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
