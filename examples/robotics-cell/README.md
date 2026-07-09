# Robotics Cell

This example models a warehouse robotics cell that combines deterministic
motion control, native device libraries, model-assisted recovery explanation,
drift monitoring, and patch-scoped healing.

The example is safety-oriented by design:

- Model-generated recovery plans never actuate hardware directly.
- Native hardware bindings are trusted dependencies with explicit effects.
- Sensor and planner drift can warn/degrade only after burn-in has armed the
  runtime null.
- The supervision tree safe-stops first, falls back second, and only then
  allows a patch-scoped healer.
