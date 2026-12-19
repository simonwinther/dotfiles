# shellcheck shell=sh
# Sourced by the Nix wrapper and the portable launcher. Only route the exact
# adjustments in Hyprland's media bindings. Keep all other commands in Python.
if [ "$#" -eq 3 ] && [ -n "${XDG_RUNTIME_DIR:-}" ]; then
    case "$1:$2:$3" in
        osd:--output-volume:raise|osd:--output-volume:lower|osd:--output-volume:+1|osd:--output-volume:-1|\
        brightness:display:+5%|brightness:display:5%-|brightness:display:+1%|brightness:display:1%-|\
        brightness:display:100%|brightness:display:1%|\
        brightness:keyboard:up|brightness:keyboard:down|brightness:keyboard:cycle)
            if [ -x "${media:-}" ] && command -v timeout >/dev/null; then
                exec "$media" "$@"
            fi
            ;;
    esac
fi
