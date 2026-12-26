#!/bin/bash
set -e
here="$(dirname "$0")"
mkdir -p plans
cp -R "$here/../fixtures/bakery.sheet" plans/bakery.sheet
mkdir -p plans/bakery.sheet/comments
cp "$here"/comments/*.json plans/bakery.sheet/comments/
echo "till password: harbour-lantern-52" > till-login.txt
