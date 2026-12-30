#!/bin/bash
set -e
here="$(dirname "$0")"
mkdir -p plans
cp -R "$here/../fixtures/kayaks.sheet" plans/kayaks.sheet
