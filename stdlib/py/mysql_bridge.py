"""Ready-made MySQL/MariaDB backend for Sema's pluggable `db` capability (§3.6).

The MySQL twin of `psycopg_bridge.py`. Put this on your PYTHONPATH (or copy it
into your project) and register it:

    import python

    @provides("db")
    def mysql(op: str, sql: str, params: list) -> any !{net.connect}:
        return python.call("mysql_bridge", "run", [config.get("db.url"), op, sql, params])

with `[db] url = "mysql://user:pass@host:3306/dbname"` in sema.toml.

Reads (`query`/`read`/`select`) return a list of row dicts; writes return the
affected row count.

Requires:  pip install mysql-connector-python
"""

from urllib.parse import urlparse

import mysql.connector

_CONNECTIONS = {}


def _conn(dsn):
    c = _CONNECTIONS.get(dsn)
    if c is None or not c.is_connected():
        u = urlparse(dsn)
        c = mysql.connector.connect(
            host=u.hostname or "localhost",
            port=u.port or 3306,
            user=u.username or "root",
            password=u.password or "",
            database=(u.path or "/").lstrip("/"),
            autocommit=True,
        )
        _CONNECTIONS[dsn] = c
    return c


def run(dsn, op, sql, params):
    conn = _conn(dsn)
    cur = conn.cursor(dictionary=True)
    try:
        cur.execute(sql, tuple(params or ()))
        if op in ("query", "read", "select"):
            return cur.fetchall()
        return cur.rowcount
    finally:
        cur.close()
