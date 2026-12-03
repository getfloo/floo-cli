"""Persist one sales snapshot per week; serve the most recent one."""
import csv
import os
import sys
from datetime import datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path

import psycopg
from flask import Flask, jsonify, render_template
from psycopg.rows import dict_row
from psycopg.types.json import Jsonb

ROOT = Path(__file__).resolve().parent
web = Flask(__name__, template_folder=str(ROOT))


def connect():
    return psycopg.connect(os.environ["DATABASE_URL"], row_factory=dict_row)


def summarize():
    products = {}
    with (ROOT / "sales.csv").open(newline="") as source:
        for row in csv.DictReader(source):
            item = products.setdefault(row["Product"], {"units": 0, "revenue": Decimal(0)})
            item["units"] += int(row["Units Sold"])
            item["revenue"] += Decimal(row["Revenue"])
    return [{"name": name, "units": item["units"], "revenue": str(item["revenue"])}
            for name, item in sorted(products.items())]


def refresh(*, initialize=False):
    products = summarize()
    now = datetime.now(timezone.utc)
    week = now.date() - timedelta(days=now.weekday())
    with connect() as db:
        if initialize:
            db.execute("""CREATE TABLE IF NOT EXISTS weekly_sales (
                week date PRIMARY KEY, refreshed_at timestamptz NOT NULL,
                refreshes integer NOT NULL, products jsonb NOT NULL)""")
        conflict = "DO NOTHING" if initialize else """DO UPDATE SET
            products = EXCLUDED.products, refreshed_at = EXCLUDED.refreshed_at,
            refreshes = weekly_sales.refreshes + 1"""
        db.execute("""INSERT INTO weekly_sales VALUES (%s, %s, %s, %s)
                      ON CONFLICT (week) """ + conflict,
                   (week, now, 0 if initialize else 1, Jsonb(products)))


def latest():
    with connect() as db:
        row = db.execute("SELECT * FROM weekly_sales ORDER BY week DESC LIMIT 1").fetchone()
    items = row["products"]
    return dict(week=row["week"].isoformat(), refreshed_at=row["refreshed_at"].isoformat(),
                refreshes=row["refreshes"], products=items, units=sum(it["units"] for it in items),
                revenue=str(sum(Decimal(it["revenue"]) for it in items)))


@web.get("/")
def dashboard():
    return render_template("report.html", report=latest())


@web.get("/api/report")
def report_json():
    return jsonify(latest())


if __name__ == "__main__":
    if sys.argv[1:] not in (["initialize"], ["refresh"]):
        raise SystemExit("Usage: python report.py initialize|refresh")
    refresh(initialize=sys.argv[1] == "initialize")
