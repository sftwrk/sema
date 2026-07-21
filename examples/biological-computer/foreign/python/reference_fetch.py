from __future__ import annotations

import json

from reference_backend import fetch_reference


if __name__ == "__main__":
    print(json.dumps(fetch_reference(), sort_keys=True))
