#!/bin/bash
set -e
here="$(dirname "$0")"
mkdir -p plans
cp -R "$here/../fixtures/bakery.sheet" plans/bakery.sheet
sed -i 's/=SUM(B4:B6)/=SUM(B4:B5)/; s/(B3-B4-B5-B6)/(B3-B7)/' plans/bakery.sheet/sheets/plan.cells
