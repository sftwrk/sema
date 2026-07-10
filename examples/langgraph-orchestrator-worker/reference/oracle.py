"""Standalone behavioral model for the Sema orchestrator-worker example.

This intentionally has no LangGraph dependency and is not an upstream-parity
oracle. A release parity lane must execute the pinned LangGraph runtime.
"""

SECTIONS = ("Context", "Methods", "Risks")


def run_report(topic: str) -> str:
    report = [f"{section}: {topic}" for section in SECTIONS]
    return "calls=3\n" + "\n".join(report)


if __name__ == "__main__":
    print(run_report("Reliable agent workflows"))
