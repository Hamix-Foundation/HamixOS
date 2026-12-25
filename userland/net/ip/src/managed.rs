use alloc::vec::Vec;
use core::ops::{Deref, DerefMut};

#[derive(Debug)]
pub enum ManagedSlice<'a, T: 'a> {
    Borrowed(&'a mut [T]),
    Owned(Vec<T>),
}

impl<'a, T: 'a> From<&'a mut [T]> for ManagedSlice<'a, T> {
    fn from(slice: &'a mut [T]) -> Self {
        Self::Borrowed(slice)
    }
}

impl<T> From<Vec<T>> for ManagedSlice<'_, T> {
    fn from(vec: Vec<T>) -> Self {
        Self::Owned(vec)
    }
}

impl<T, const N: usize> From<[T; N]> for ManagedSlice<'_, T> {
    fn from(array: [T; N]) -> Self {
        Self::Owned(array.into())
    }
}

impl<T> Deref for ManagedSlice<'_, T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        match self {
            Self::Borrowed(slice) => slice,
            Self::Owned(vec) => vec,
        }
    }
}

impl<T> DerefMut for ManagedSlice<'_, T> {
    fn deref_mut(&mut self) -> &mut [T] {
        match self {
            Self::Borrowed(slice) => slice,
            Self::Owned(vec) => vec,
        }
    }
}
