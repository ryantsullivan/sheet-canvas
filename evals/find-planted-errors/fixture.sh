#!/bin/bash
set -e
here="$(dirname "$0")"
mkdir -p plans
cp -R "$here/../fixtures/bakery.sheet" plans/bakery.sheet
plan=plans/bakery.sheet/sheets/plan.cells
# 1. A number typed over the revenue of 2028.
sed -i '/^B3 /a C3   455000  @calc fmt:currency0' "$plan"
# 2. The ingredients of 2029 use the price of a loaf.
sed -i '/^B4 /a D4   =D2*PricePerLoaf  @calc fmt:currency0' "$plan"
# 3. The pay rise of 2029 is typed inside the formula.
sed -i '/^C5 /a D5   =C5*1.05  @calc fmt:currency0' "$plan"
# 4. The total cost leaves out the rent, and the check beneath cannot tell.
sed -i 's/=SUM(B4:B6)/=SUM(B4:B5)/; s/(B3-B4-B5-B6)/(B3-B7)/' "$plan"
# 5. The total over three years adds two.
sed -i 's/=SUM(Plan!B8:D8)/=SUM(Plan!B8:C8)/' plans/bakery.sheet/sheets/summary.cells
