#!/bin/sh
set -eu
outdir=$1
cd "$(dirname "$0")"
sdk_root=${ANDROID_HOME:-${ANDROID_SDK_ROOT:?Android SDK is required}}
export ANDROID_NDK_HOME="$sdk_root/ndk/28.2.13676358"
cargo ndk --platform 31 -t arm64-v8a -o "$outdir" build --locked --release --lib
