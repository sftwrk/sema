"""Ready-made PostgreSQL backend for Sema's pluggable `db` capability (§3.6).

This is the "glue" so you don't have to write it. Put this file on your
PYTHONPATH (or copy it into your project), then register it as the db backend:

    import python

    @provides("db")
    def postgres(op: str, sql: str, params: list) -> any !{net.connect}:
        return python.call("psycopg_bridge", "run", [config.get("db.url"), op, sql, params])

with `[db] url = "postgres://user:pass@host:5432/dbname"` in sema.toml.

Every `db.*` call arrives as `(op, sql, params)`. Reads (`query`/`read`/`select`)
return a list of row dicts; writes return the affected row count — exactly the
contract the Sema runtime expects.

Requires:  pip install "psycopg[binary]"
"""

import psycopg

_CONNECTIONS = {}


def _conn(dsn):
    """One pooled, autocommit connection per DSN (reused across calls)."""
    c = _CONNECTIONS.get(dsn)
    if c is None or getattr(c, "closed", False):
        c = psycopg.connect(dsn, autocommit=True)
        _CONNECTIONS[dsn] = c
    return c


def run(dsn, op, sql, params):
    conn = _conn(dsn)
    with conn.cursor() as cur:
        cur.execute(sql, params or None)
        if op in ("query", "read", "select"):
            cols = [d.name for d in cur.description] if cur.description else []
            return [dict(zip(cols, row)) for row in cur.fetchall()]
        return cur.rowcount
