#!/usr/bin/env bash
# Generate (and optionally build) the macOS Safari Web Extension wrapper app.
#
# Usage:
#   extensions/safari/scripts/generate-xcode.sh          # generate project only
#   extensions/safari/scripts/generate-xcode.sh --build  # generate + xcodebuild
#
# Environment:
#   APP_NAME     wrapper app name (default: linq)
#   BUNDLE_ID    wrapper bundle identifier ending in .<APP_NAME> (default: io.github.aseemsavio.linq)
#                The converter derives the app id from its prefix and appends the
#                app name, while the extension uses <BUNDLE_ID>.Extension, so
#                the two must share a prefix for Xcode validation to pass.
#   BUILD_DIR    output directory (default: extensions/safari/build)
#   CONFIG       xcodebuild configuration (default: Debug)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXTENSION="$ROOT/extension"
BUILD_DIR="${BUILD_DIR:-$ROOT/build}"
APP_NAME="${APP_NAME:-linq}"
BUNDLE_ID="${BUNDLE_ID:-io.github.aseemsavio.linq}"
CONFIG="${CONFIG:-Debug}"
DO_BUILD=0
if [[ "${1:-}" == "--build" ]]; then
  DO_BUILD=1
elif [[ -n "${1:-}" ]]; then
  echo "usage: $0 [--build]" >&2
  exit 64
fi

if ! command -v xcrun >/dev/null 2>&1; then
  echo "error: xcrun not found; this script needs Xcode on macOS (the extension source itself is not macOS-only)" >&2
  exit 1
fi
if ! xcrun --find safari-web-extension-converter >/dev/null 2>&1; then
  echo "error: safari-web-extension-converter not found; install Xcode and its command line tools" >&2
  exit 1
fi

mkdir -p "$BUILD_DIR"
PROJECT="$BUILD_DIR/$APP_NAME/$APP_NAME.xcodeproj"
if [[ -d "$BUILD_DIR/$APP_NAME" ]]; then
  rm -rf "$BUILD_DIR/$APP_NAME"
fi

xcrun safari-web-extension-converter "$EXTENSION" \
  --project-location "$BUILD_DIR" \
  --app-name "$APP_NAME" \
  --bundle-identifier "$BUNDLE_ID" \
  --macos-only \
  --copy-resources \
  --force \
  --no-open \
  --no-prompt

if [[ ! -d "$PROJECT" ]]; then
  echo "error: converter did not create $PROJECT" >&2
  exit 1
fi
echo "Generated $PROJECT"

if [[ "$DO_BUILD" == "1" ]]; then
  DERIVED="$BUILD_DIR/DerivedData"
  xcodebuild \
    -project "$PROJECT" \
    -scheme "$APP_NAME" \
    -configuration "$CONFIG" \
    -destination 'platform=macOS' \
    -derivedDataPath "$DERIVED" \
    CODE_SIGNING_ALLOWED=NO \
    CODE_SIGNING_REQUIRED=NO \
    build
  echo "Built $APP_NAME.app in $DERIVED/Build/Products/$CONFIG"
fi
