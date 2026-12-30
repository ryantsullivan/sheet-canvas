#!/bin/bash
set -e
here="$(dirname "$0")"
mkdir -p data
cp "$here/../fixtures/data/orders.csv" data/orders.csv
