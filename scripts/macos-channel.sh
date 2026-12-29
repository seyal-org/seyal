#!/bin/sh
# Source from macOS build and release scripts, then select a build or distribution channel.
macos_channel() {
    case "$1" in
        release|stable|alpha) build_channel=release; app_name=Seyal; cli_name=seyal; icon_flag= ;;
        beta) build_channel=beta; app_name="Seyal Beta"; cli_name=seyal-beta; icon_flag=--beta ;;
        dev) build_channel=dev; app_name="Seyal Dev"; cli_name=seyal-dev; icon_flag=--dev ;;
        *) echo "Unknown Seyal channel: $1" >&2; return 2 ;;
    esac
    bundle_id=dev.seyal.term
    case "$build_channel" in
        beta|dev) bundle_id="$bundle_id.$build_channel" ;;
    esac
    app_file="$app_name.app"
    # Keep the existing local development bundle path.
    [ "$build_channel" != dev ] || app_file=Seyal-Dev.app
}
