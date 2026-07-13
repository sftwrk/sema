# Dense linear-algebra solvers

This runnable project demonstrates Sema's bounded dense-real SVD-derived
operations:

- `pinv(matrix)` / `pseudoinverse(matrix)` return a `cols × rows`
  Moore-Penrose pseudoinverse.
- `cond(matrix)` / `condition_number(matrix)` return the spectral 2-norm
  condition number; numerical rank deficiency is represented by positive
  infinity.
- `lstsq(matrix, rhs)` / `least_squares(matrix, rhs)` return
  `(solution, residual_norm, numerical_rank, singular_values)`.

All three operations use the same public cutoff,
`largest_singular_value × max(rows, cols) × f64::EPSILON`, accept only finite,
nonempty, rank-2 dense-real matrices, and reject work beyond the documented
resource ceiling.

```sh
sema check examples/dense-linalg-solvers
SEMA_STRICT=1 sema run examples/dense-linalg-solvers
sema assure examples/dense-linalg-solvers --grade silver
```
