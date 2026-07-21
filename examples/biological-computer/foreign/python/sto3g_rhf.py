from __future__ import annotations

import math
from typing import Any

import numpy as np

EXPONENTS = np.asarray([3.42525091, 0.62391373, 0.16885540])
COEFFICIENTS = np.asarray([0.15432897, 0.53532814, 0.44463454])
ANGSTROM_PER_BOHR = 0.529177210903


def boys0(value: float) -> float:
    if value < 1e-12:
        return 1.0
    root = math.sqrt(value)
    return 0.5 * math.sqrt(math.pi / value) * math.erf(root)


def primitive_norm(exponent: float) -> float:
    return (2.0 * exponent / math.pi) ** 0.75


def overlap_primitive(alpha: float, beta: float, left: np.ndarray, right: np.ndarray) -> float:
    combined = alpha + beta
    reduced = alpha * beta / combined
    return (
        primitive_norm(alpha)
        * primitive_norm(beta)
        * (math.pi / combined) ** 1.5
        * math.exp(-reduced * float(np.dot(left - right, left - right)))
    )


def kinetic_primitive(alpha: float, beta: float, left: np.ndarray, right: np.ndarray) -> float:
    combined = alpha + beta
    reduced = alpha * beta / combined
    distance_squared = float(np.dot(left - right, left - right))
    return reduced * (3.0 - 2.0 * reduced * distance_squared) * overlap_primitive(alpha, beta, left, right)


def attraction_primitive(
    alpha: float,
    beta: float,
    left: np.ndarray,
    right: np.ndarray,
    center: np.ndarray,
    charge: float,
) -> float:
    combined = alpha + beta
    reduced = alpha * beta / combined
    product_center = (alpha * left + beta * right) / combined
    return (
        -charge
        * primitive_norm(alpha)
        * primitive_norm(beta)
        * 2.0
        * math.pi
        / combined
        * math.exp(-reduced * float(np.dot(left - right, left - right)))
        * boys0(combined * float(np.dot(product_center - center, product_center - center)))
    )


def repulsion_primitive(
    alpha: float,
    beta: float,
    gamma: float,
    delta: float,
    first: np.ndarray,
    second: np.ndarray,
    third: np.ndarray,
    fourth: np.ndarray,
) -> float:
    left_combined = alpha + beta
    right_combined = gamma + delta
    left_reduced = alpha * beta / left_combined
    right_reduced = gamma * delta / right_combined
    left_center = (alpha * first + beta * second) / left_combined
    right_center = (gamma * third + delta * fourth) / right_combined
    boys_argument = (
        left_combined
        * right_combined
        / (left_combined + right_combined)
        * float(np.dot(left_center - right_center, left_center - right_center))
    )
    return (
        primitive_norm(alpha)
        * primitive_norm(beta)
        * primitive_norm(gamma)
        * primitive_norm(delta)
        * 2.0
        * math.pi**2.5
        / (left_combined * right_combined * math.sqrt(left_combined + right_combined))
        * math.exp(-left_reduced * float(np.dot(first - second, first - second)))
        * math.exp(-right_reduced * float(np.dot(third - fourth, third - fourth)))
        * boys0(boys_argument)
    )


def contracted_pair(
    operation: Any,
    left: np.ndarray,
    right: np.ndarray,
    *extra: Any,
) -> float:
    value = 0.0
    for alpha, alpha_coefficient in zip(EXPONENTS, COEFFICIENTS, strict=True):
        for beta, beta_coefficient in zip(EXPONENTS, COEFFICIENTS, strict=True):
            value += alpha_coefficient * beta_coefficient * operation(alpha, beta, left, right, *extra)
    return value


def contracted_repulsion(centers: list[np.ndarray]) -> float:
    value = 0.0
    for alpha, alpha_coefficient in zip(EXPONENTS, COEFFICIENTS, strict=True):
        for beta, beta_coefficient in zip(EXPONENTS, COEFFICIENTS, strict=True):
            for gamma, gamma_coefficient in zip(EXPONENTS, COEFFICIENTS, strict=True):
                for delta, delta_coefficient in zip(EXPONENTS, COEFFICIENTS, strict=True):
                    value += (
                        alpha_coefficient
                        * beta_coefficient
                        * gamma_coefficient
                        * delta_coefficient
                        * repulsion_primitive(alpha, beta, gamma, delta, *centers)
                    )
    return value


def solve_h2(
    positions_angstrom: list[list[float]],
    point_charge_positions_angstrom: list[list[float]],
    point_charges_e: list[float],
    *,
    maximum_iterations: int = 100,
    density_tolerance: float = 1e-12,
) -> dict[str, Any]:
    if len(positions_angstrom) != 2 or len(point_charge_positions_angstrom) != len(point_charges_e):
        raise ValueError("NativeRhfInputInvalid: expected H2 and paired point charges")
    if not 0 < maximum_iterations <= 1000 or density_tolerance <= 0.0:
        raise ValueError("NativeRhfInputInvalid: invalid SCF bounds")
    nuclei = np.asarray(positions_angstrom, dtype=np.float64) / ANGSTROM_PER_BOHR
    point_centers = np.asarray(point_charge_positions_angstrom, dtype=np.float64) / ANGSTROM_PER_BOHR
    point_charges = np.asarray(point_charges_e, dtype=np.float64)
    if not np.isfinite(nuclei).all() or not np.isfinite(point_centers).all() or not np.isfinite(point_charges).all():
        raise ValueError("NativeRhfInputInvalid: non-finite geometry")
    overlap = np.empty((2, 2))
    core = np.empty((2, 2))
    repulsion = np.empty((2, 2, 2, 2))
    charge_centers = [(position, 1.0) for position in nuclei] + list(zip(point_centers, point_charges, strict=True))
    for left in range(2):
        for right in range(2):
            overlap[left, right] = contracted_pair(overlap_primitive, nuclei[left], nuclei[right])
            attraction = sum(
                contracted_pair(attraction_primitive, nuclei[left], nuclei[right], center, charge)
                for center, charge in charge_centers
            )
            core[left, right] = contracted_pair(kinetic_primitive, nuclei[left], nuclei[right]) + attraction
            for third in range(2):
                for fourth in range(2):
                    repulsion[left, right, third, fourth] = contracted_repulsion(
                        [nuclei[left], nuclei[right], nuclei[third], nuclei[fourth]]
                    )
    eigenvalues, eigenvectors = np.linalg.eigh(overlap)
    if np.min(eigenvalues) <= 0.0:
        raise ValueError("NativeRhfInputInvalid: singular overlap matrix")
    orthogonalizer = eigenvectors @ np.diag(eigenvalues**-0.5) @ eigenvectors.T
    density = np.zeros((2, 2))
    converged = False
    iteration = 0
    for iteration in range(1, maximum_iterations + 1):
        fock = core + np.einsum("cd,abcd->ab", density, repulsion) - 0.5 * np.einsum(
            "cd,acbd->ab", density, repulsion
        )
        _, coefficients_orthogonal = np.linalg.eigh(orthogonalizer.T @ fock @ orthogonalizer)
        occupied = (orthogonalizer @ coefficients_orthogonal)[:, 0]
        updated_density = 2.0 * np.outer(occupied, occupied)
        if float(np.max(np.abs(updated_density - density))) <= density_tolerance:
            density = updated_density
            converged = True
            break
        density = updated_density
    if not converged:
        raise RuntimeError("NativeRhfNotConverged: SCF iteration bound exhausted")
    fock = core + np.einsum("cd,abcd->ab", density, repulsion) - 0.5 * np.einsum(
        "cd,acbd->ab", density, repulsion
    )
    electronic_energy = 0.5 * float(np.sum(density * (core + fock)))
    nuclear_energy = 1.0 / float(np.linalg.norm(nuclei[0] - nuclei[1]))
    for nucleus in nuclei:
        nuclear_energy += sum(
            charge / float(np.linalg.norm(nucleus - center))
            for center, charge in zip(point_centers, point_charges, strict=True)
        )
    total_energy = electronic_energy + nuclear_energy
    if not math.isfinite(total_energy):
        raise FloatingPointError("NativeRhfNonFinite: energy is non-finite")
    return {"energy_hartree": total_energy, "iterations": iteration, "converged": converged}
