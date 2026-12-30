"""Makes the files that tests/files.rs reads. Needs pyarrow and openpyxl; run it from this folder."""

from datetime import date, datetime, time, timezone
from decimal import Decimal

import openpyxl
import pyarrow as pa
import pyarrow.parquet as pq
from openpyxl.utils.datetime import CALENDAR_MAC_1904

days = [date(2027, 1, 5), None, date(2027, 2, 28)]
at = datetime(2027, 1, 5, 9, 30, 15, 999999, tzinfo=timezone.utc)
types = pa.table(
    {
        "Station": pa.array(["Harbour", "Zürich", None]),
        "Rides": pa.array([10, None, 7], pa.int32()),
        "Small": pa.array([200, None, 7], pa.uint8()),
        "Share": pa.array([0.1, 0.25, None], pa.float32()),
        "Cost": pa.array([Decimal("0.10"), Decimal("-1234.56"), None], pa.decimal128(12, 2)),
        "Wide": pa.array([Decimal("0.10"), Decimal("-1234.56"), None], pa.decimal128(30, 2)),
        "Day": pa.array(days, pa.date32()),
        "At": pa.array([at, None, at], pa.timestamp("ns", tz="UTC")),
        "Clock": pa.array([time(12, 0), None, time(6, 0)], pa.time64("us")),
        "Open": pa.array([True, False, None]),
        "Code": pa.array([9007199254740993, 1, 2], pa.int64()),
        "Kind": pa.array(["a", "b", "a"]).dictionary_encode(),
        "Tags": pa.array([["x"], [], None], pa.list_(pa.string())),
    }
)
for codec in ["none", "snappy", "gzip", "brotli", "lz4", "zstd"]:
    pq.write_table(types, f"types-{codec}.parquet", compression=codec, row_group_size=2)

orders = pa.array([Decimal(12345678901234567890 + i % 2) for i in range(100_002)], pa.decimal128(20, 0))
# Ids that grow too long only after the rows that are looked at first.
ids = pa.array([1] * 100_001 + [9007199254740993], pa.int64())
pq.write_table(pa.table({"Id": ids, "Order": orders}), "late-long.parquet", compression="zstd")

book = openpyxl.Workbook()
book.epoch = CALENDAR_MAC_1904
sheet = book.active
sheet.append(["Day", "Start", "Double"])
sheet.append([date(2027, 1, 5), time(9, 0), "=B2*2"])
sheet.append([date(2027, 1, 6), time(9, 30), "=B3*2"])
book.save("days-from-1904.xlsx")
