#![forbid(unsafe_code)]

pub type Distance = f64;

/// The spatial distance API used by Turso's dense-vector operations.
pub trait SpatialSimilarity
where
    Self: Sized,
{
    fn cos(a: &[Self], b: &[Self]) -> Option<Distance>;
    fn dot(a: &[Self], b: &[Self]) -> Option<Distance>;
    fn l2sq(a: &[Self], b: &[Self]) -> Option<Distance>;
    fn l2(a: &[Self], b: &[Self]) -> Option<Distance>;

    fn sqeuclidean(a: &[Self], b: &[Self]) -> Option<Distance> {
        Self::l2sq(a, b)
    }

    fn euclidean(a: &[Self], b: &[Self]) -> Option<Distance> {
        Self::l2(a, b)
    }

    fn inner(a: &[Self], b: &[Self]) -> Option<Distance> {
        Self::dot(a, b)
    }

    fn cosine(a: &[Self], b: &[Self]) -> Option<Distance> {
        Self::cos(a, b)
    }
}

macro_rules! impl_spatial_similarity {
    ($number:ty) => {
        impl SpatialSimilarity for $number {
            fn cos(a: &[Self], b: &[Self]) -> Option<Distance> {
                equal_length(a, b)?;
                let (dot, norm_a, norm_b) = a.iter().zip(b).fold(
                    (0.0, 0.0, 0.0),
                    |(dot, norm_a, norm_b), (&left, &right)| {
                        let left = left as f64;
                        let right = right as f64;
                        (
                            dot + left * right,
                            norm_a + left * left,
                            norm_b + right * right,
                        )
                    },
                );
                if norm_a == 0.0 || norm_b == 0.0 {
                    return Some(0.0);
                }
                Some(1.0 - dot / (norm_a * norm_b).sqrt())
            }

            fn dot(a: &[Self], b: &[Self]) -> Option<Distance> {
                equal_length(a, b)?;
                Some(
                    a.iter()
                        .zip(b)
                        .map(|(&left, &right)| (left as f64) * (right as f64))
                        .sum(),
                )
            }

            fn l2sq(a: &[Self], b: &[Self]) -> Option<Distance> {
                equal_length(a, b)?;
                Some(
                    a.iter()
                        .zip(b)
                        .map(|(&left, &right)| {
                            let difference = (left as f64) - (right as f64);
                            difference * difference
                        })
                        .sum(),
                )
            }

            fn l2(a: &[Self], b: &[Self]) -> Option<Distance> {
                Self::l2sq(a, b).map(f64::sqrt)
            }
        }
    };
}

fn equal_length<T>(a: &[T], b: &[T]) -> Option<()> {
    (a.len() == b.len()).then_some(())
}

impl_spatial_similarity!(f32);
impl_spatial_similarity!(f64);

#[cfg(test)]
mod tests {
    use super::SpatialSimilarity;

    #[test]
    fn computes_turso_dense_vector_distances() {
        let a = [1.0_f32, 2.0];
        let b = [2.0_f32, 4.0];
        assert!((f32::dot(&a, &b).unwrap() - 10.0).abs() < f64::EPSILON);
        assert!(f32::cosine(&a, &b).unwrap().abs() < f64::EPSILON);
        assert!((f32::euclidean(&a, &b).unwrap() - 5.0_f64.sqrt()).abs() < f64::EPSILON);
    }

    #[test]
    fn rejects_mismatched_vector_lengths() {
        assert!(f64::cosine(&[1.0], &[1.0, 2.0]).is_none());
        assert!(f64::dot(&[1.0], &[]).is_none());
        assert!(f64::euclidean(&[], &[1.0]).is_none());
    }
}
