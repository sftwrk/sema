use sema_math::{
    autocorrelation_value, dft_value, fft_value, haar_wavelet_value, hilbert_transform_value,
    ifft_value, radon_transform_value, stft_value, Complex64, MathError, MathValue,
};

fn complex_vector(value: MathValue) -> Vec<Complex64> {
    let MathValue::ComplexVector(values) = value else {
        panic!("expected complex vector")
    };
    values
}

fn close(left: Complex64, right: Complex64, tolerance: f64) {
    assert!(
        (left.real() - right.real()).abs() <= tolerance
            && (left.imag() - right.imag()).abs() <= tolerance,
        "left=({}, {}i), right=({}, {}i)",
        left.real(),
        left.imag(),
        right.real(),
        right.imag()
    );
}

#[test]
fn dft_fft_and_ifft_share_one_normalization_contract() {
    let impulse = MathValue::Vector(vec![1.0, 0.0, -1.0, 0.0]);
    let expected = [0.0, 2.0, 0.0, 2.0];
    for transform in [dft_value(&impulse).unwrap(), fft_value(&impulse).unwrap()] {
        let values = complex_vector(transform);
        for (value, expected) in values.into_iter().zip(expected) {
            close(value, Complex64::from_real(expected).unwrap(), 1e-12);
        }
    }

    for samples in [
        vec![1.0, -2.0, 3.0, -4.0, 5.0],
        vec![1.0, -2.0, 3.0, -4.0, 5.0, -6.0, 7.0, -8.0],
    ] {
        let input = MathValue::Vector(samples.clone());
        let direct = complex_vector(dft_value(&input).unwrap());
        let fast = complex_vector(fft_value(&input).unwrap());
        for (left, right) in direct.into_iter().zip(fast) {
            close(left, right, 2e-12);
        }
        let roundtrip = complex_vector(ifft_value(&fft_value(&input).unwrap()).unwrap());
        for (actual, expected) in roundtrip.into_iter().zip(samples) {
            close(actual, Complex64::from_real(expected).unwrap(), 2e-12);
        }
    }
}

#[test]
fn complex_autocorrelation_is_full_and_hermitian() {
    let real =
        complex_vector(autocorrelation_value(&MathValue::Vector(vec![1.0, 2.0, 3.0])).unwrap());
    for (actual, expected) in real.into_iter().zip([3.0, 8.0, 14.0, 8.0, 3.0]) {
        close(actual, Complex64::from_real(expected).unwrap(), 1e-12);
    }

    let input = MathValue::ComplexVector(vec![
        Complex64::new(1.0, 2.0).unwrap(),
        Complex64::new(-3.0, 0.5).unwrap(),
        Complex64::new(2.0, -1.0).unwrap(),
    ]);
    let values = complex_vector(autocorrelation_value(&input).unwrap());
    for index in 0..values.len() {
        close(
            values[index],
            values[values.len() - 1 - index].conjugate(),
            1e-12,
        );
    }
    assert_eq!(values[values.len() / 2].imag(), 0.0);
}

#[test]
fn stft_hilbert_and_haar_have_deterministic_shapes_and_invariants() {
    let signal = MathValue::Vector(vec![1.0, 2.0, 3.0, 4.0]);
    let MathValue::ComplexMatrix { rows, cols, data } = stft_value(&signal, 2, 1).unwrap() else {
        panic!("expected complex STFT matrix")
    };
    assert_eq!((rows, cols, data.len()), (3, 2, 6));
    assert!(data.iter().any(|value| value.real() != 0.0));

    let analytic = complex_vector(hilbert_transform_value(&signal).unwrap());
    for (value, expected) in analytic.into_iter().zip([1.0, 2.0, 3.0, 4.0]) {
        assert!((value.real() - expected).abs() <= 2e-12, "{value:?}");
    }

    let MathValue::Vector(coefficients) =
        haar_wavelet_value(&MathValue::Vector(vec![1.0, 1.0, -1.0, -1.0]), 2).unwrap()
    else {
        panic!("real Haar input must stay real")
    };
    for (actual, expected) in coefficients.into_iter().zip([0.0, 2.0, 0.0, 0.0]) {
        assert!((actual - expected).abs() <= 1e-12, "{actual} != {expected}");
    }
}

#[test]
fn radon_projection_preserves_total_mass_per_angle() {
    let image = MathValue::Matrix {
        rows: 2,
        cols: 3,
        data: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
    };
    let angles = MathValue::Vector(vec![0.0, 0.3, std::f64::consts::FRAC_PI_2]);
    let MathValue::Matrix { rows, cols, data } = radon_transform_value(&image, &angles).unwrap()
    else {
        panic!("expected real sinogram")
    };
    assert_eq!(rows, 3);
    assert_eq!(cols % 2, 1);
    for projection in data.chunks_exact(cols) {
        assert!((projection.iter().sum::<f64>() - 21.0).abs() <= 1e-12);
    }
}

#[test]
fn transform_shape_dtype_and_work_boundaries_fail_typed() {
    assert!(matches!(
        fft_value(&MathValue::Vector(vec![])),
        Err(MathError::DomainError { .. })
    ));
    assert!(matches!(
        dft_value(&MathValue::Vector(vec![0.0; 2_049])),
        Err(MathError::ResourceLimit { .. })
    ));
    assert!(matches!(
        stft_value(&MathValue::Vector(vec![1.0, 2.0]), 3, 1),
        Err(MathError::DomainError { .. })
    ));
    assert!(matches!(
        haar_wavelet_value(&MathValue::Vector(vec![1.0, 2.0, 3.0]), 1),
        Err(MathError::ShapeError { .. })
    ));
    assert!(matches!(
        hilbert_transform_value(&MathValue::ComplexVector(vec![
            Complex64::new(1.0, 1.0).unwrap()
        ])),
        Err(MathError::DTypeError { .. })
    ));
}
