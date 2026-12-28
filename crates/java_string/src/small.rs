use hipstr::LocalHipBytes;

use std::borrow::{Borrow, BorrowMut, Cow};
use std::collections::{Bound, TryReserveError};
use std::convert::Infallible;
use std::fmt::{Debug, Display, Formatter, Write};
use std::hash::{Hash, Hasher};
use std::iter::FusedIterator;
use std::ops::{
    Add, AddAssign, Deref, DerefMut, Index, IndexMut, Range, RangeBounds, RangeFrom, RangeFull,
    RangeInclusive, RangeTo, RangeToInclusive,
};
use std::str::FromStr;
use std::{ptr, slice};

use crate::validations::{
    run_utf8_full_validation_from_semi, run_utf8_semi_validation, to_range_checked,
};
use crate::{Chars, FromUtf8Error, JavaCodePoint, JavaStr, JavaString, Utf8Error};

#[derive(Default, PartialEq, PartialOrd, Eq, Ord)]
#[repr(transparent)]
pub struct SmallJavaString {
    vec: LocalHipBytes<'static>,
}

#[allow(clippy::multiple_inherent_impl)]
impl SmallJavaString {
    #[inline]
    #[must_use]
    pub const fn new() -> SmallJavaString {
        SmallJavaString {
            vec: LocalHipBytes::new(),
        }
    }

    #[inline]
    #[must_use]
    pub fn with_capacity(capacity: usize) -> SmallJavaString {
        SmallJavaString {
            vec: LocalHipBytes::with_capacity(capacity),
        }
    }

    /// Converts `vec` to a `SmallJavaString` if it is fully-valid UTF-8, i.e. UTF-8
    /// without surrogate code points. See [`String::from_utf8`].
    #[inline]
    pub fn from_full_utf8(vec: LocalHipBytes<'static>) -> Result<SmallJavaString, FromUtf8Error> {
        match std::str::from_utf8(&vec) {
            Ok(..) => Ok(SmallJavaString { vec }),
            Err(e) => Err(FromUtf8Error {
                bytes: vec.to_vec(),
                error: e.into(),
            }),
        }
    }

    /// Converts `vec` to a `SmallJavaString` if it is semi-valid UTF-8, i.e. UTF-8
    /// with surrogate code points.
    ///
    /// ```
    /// # use java_string::{JavaCodePoint, SmallJavaString};
    ///
    /// assert_eq!(
    ///     SmallJavaString::from_semi_utf8(b"Hello World!".into()).unwrap(),
    ///     "Hello World!"
    /// );
    /// assert_eq!(
    ///     SmallJavaString::from_semi_utf8([0xf0, 0x9f, 0x92, 0x96].into()).unwrap(),
    ///     "💖"
    /// );
    /// assert_eq!(
    ///     SmallJavaString::from_semi_utf8([0xed, 0xa0, 0x80].into()).unwrap(),
    ///     SmallJavaString::from(JavaCodePoint::from_u32(0xd800).unwrap())
    /// );
    /// assert!(SmallJavaString::from_semi_utf8([0xed].into()).is_err());
    /// ```
    pub fn from_semi_utf8(vec: LocalHipBytes<'static>) -> Result<SmallJavaString, FromUtf8Error> {
        match run_utf8_semi_validation(&vec) {
            Ok(..) => Ok(SmallJavaString { vec }),
            Err(err) => Err(FromUtf8Error {
                bytes: vec.to_vec(),
                error: err,
            }),
        }
    }

    /// Converts `v` to a `Cow<JavaStr>`, replacing invalid semi-UTF-8 with the
    /// replacement character �.
    ///
    /// ```
    /// # use std::borrow::Cow;
    /// # use java_string::{JavaStr, SmallJavaString, SmallJavaStr};
    ///
    /// let sparkle_heart = [0xf0, 0x9f, 0x92, 0x96];
    /// let result = SmallJavaString::from_semi_utf8_lossy(&sparkle_heart);
    /// assert!(matches!(result, Cow::Borrowed(_)));
    /// assert_eq!(result, JavaStr::from_str("💖"));
    ///
    /// let foobar_with_error = [b'f', b'o', b'o', 0xed, b'b', b'a', b'r'];
    /// let result = SmallJavaString::from_semi_utf8_lossy(&foobar_with_error);
    /// assert!(matches!(result, Cow::Owned(_)));
    /// assert_eq!(result, <&SmallJavaStr>::from(JavaStr::from_str("foo�bar")));
    /// ```
    #[must_use]
    pub fn from_semi_utf8_lossy(v: &[u8]) -> Cow<'_, SmallJavaStr> {
        const REPLACEMENT: &str = "\u{FFFD}";

        match run_utf8_semi_validation(v) {
            Ok(()) => unsafe {
                // SAFETY: validation succeeded
                Cow::Borrowed(JavaStr::from_semi_utf8_unchecked(v).into())
            },
            Err(error) => {
                let mut result = unsafe {
                    // SAFETY: validation succeeded up to this index
                    SmallJavaString::from_semi_utf8_unchecked(
                        v.get_unchecked(..error.valid_up_to).into(),
                    )
                };
                result.push_str(REPLACEMENT);
                let mut index = error.valid_up_to + error.error_len.unwrap_or(1) as usize;
                loop {
                    match run_utf8_semi_validation(&v[index..]) {
                        Ok(()) => {
                            unsafe {
                                // SAFETY: validation succeeded
                                result.push_java_str(JavaStr::from_semi_utf8_unchecked(&v[index..]))
                            };
                            return Cow::Owned(result);
                        }
                        Err(error) => {
                            unsafe {
                                // SAFETY: validation succeeded up to this index
                                result.push_java_str(JavaStr::from_semi_utf8_unchecked(
                                    v.get_unchecked(index..index + error.valid_up_to),
                                ))
                            };
                            result.push_str(REPLACEMENT);
                            index += error.valid_up_to + error.error_len.unwrap_or(1) as usize;
                        }
                    }
                }
            }
        }
    }

    /// # Safety
    ///
    /// The parameter must be in semi-valid UTF-8 format, that is, UTF-8 plus
    /// surrogate code points.
    #[inline]
    #[must_use]
    pub const unsafe fn from_semi_utf8_unchecked(bytes: LocalHipBytes<'static>) -> SmallJavaString {
        SmallJavaString { vec: bytes }
    }

    /// See [`String::into_bytes`].
    #[inline]
    #[must_use]
    pub fn into_bytes(self) -> LocalHipBytes<'static> {
        self.vec
    }

    /// See [`String::as_str`].
    #[inline]
    #[must_use]
    pub fn as_java_str(&self) -> &SmallJavaStr {
        unsafe {
            // SAFETY: this str has semi-valid UTF-8
            JavaStr::from_semi_utf8_unchecked(self.vec.as_slice())
        }
        .into()
    }

    /// See [`String::as_mut_str`].
    #[inline]
    #[must_use]
    pub fn as_mut_java_str(&mut self) -> &mut SmallJavaStr {
        unsafe {
            // SAFETY: this str has semi-valid UTF-8
            JavaStr::from_semi_utf8_unchecked_mut(self.vec.to_mut_slice())
        }
        .into()
    }

    /// Tries to convert this `SmallJavaString` to a `String`, returning an error if
    /// it is not fully valid UTF-8, i.e. has no surrogate code points.
    ///
    /// ```
    /// # use java_string::{JavaCodePoint, SmallJavaString};
    ///
    /// assert_eq!(
    ///     SmallJavaString::from("Hello World!").into_string().unwrap(),
    ///     "Hello World!"
    /// );
    /// assert_eq!(
    ///     SmallJavaString::from("abc\0ℝ💣").into_string().unwrap(),
    ///     "abc\0ℝ💣"
    /// );
    ///
    /// let string_with_error = SmallJavaString::from("abc")
    ///     + SmallJavaString::from(JavaCodePoint::from_u32(0xd800).unwrap()).as_java_str();
    /// assert!(string_with_error.into_string().is_err());
    /// ```
    pub fn into_string(self) -> Result<String, Utf8Error> {
        run_utf8_full_validation_from_semi(self.as_bytes()).map(|()| unsafe {
            // SAFETY: validation succeeded
            self.into_string_unchecked()
        })
    }

    /// # Safety
    ///
    /// This string must be fully valid UTF-8, i.e. have no surrogate code
    /// points.
    #[inline]
    #[must_use]
    pub unsafe fn into_string_unchecked(self) -> String {
        // SAFETY: preconditions checked by caller
        String::from_utf8_unchecked(self.vec.to_vec())
    }

    /// See [`String::push_str`].
    #[inline]
    pub fn push_java_str(&mut self, string: &JavaStr) {
        self.vec.extend_from_slice(string.as_bytes())
    }

    /// See [`String::push_str`].
    #[inline]
    pub fn push_str(&mut self, string: &str) {
        self.vec.extend_from_slice(string.as_bytes())
    }

    /// See [`String::capacity`].
    #[inline]
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.vec.capacity()
    }

    /// See [`String::reserve`].
    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        self.vec.reserve(additional)
    }

    /// See [`String::reserve_exact`].
    #[inline]
    pub fn reserve_exact(&mut self, additional: usize) {
        self.vec.reserve_exact(additional)
    }

    /// See [`String::try_reserve`].
    #[inline]
    pub fn try_reserve(&mut self, additional: usize) -> Result<(), TryReserveError> {
        self.vec.try_reserve(additional)
    }

    /// See [`String::try_reserve_exact`].
    #[inline]
    pub fn try_reserve_exact(&mut self, additional: usize) -> Result<(), TryReserveError> {
        self.vec.try_reserve_exact(additional)
    }

    /// See [`String::shrink_to_fit`].
    #[inline]
    pub fn shrink_to_fit(&mut self) {
        self.vec.shrink_to_fit()
    }

    /// See [`String::shrink_to`].
    #[inline]
    pub fn shrink_to(&mut self, min_capacity: usize) {
        self.vec.shrink_to(min_capacity)
    }

    /// See [`String::push`].
    #[inline]
    pub fn push(&mut self, ch: char) {
        match ch.len_utf8() {
            1 => self.vec.push(ch as u8),
            _ => self
                .vec
                .extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }

    /// See [`String::push`].
    #[inline]
    pub fn push_java(&mut self, ch: JavaCodePoint) {
        match ch.len_utf8() {
            1 => self.vec.push(ch.as_u32() as u8),
            _ => self.vec.extend_from_slice(ch.encode_semi_utf8(&mut [0; 4])),
        }
    }

    /// See [`String::as_bytes`].
    #[inline]
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8] {
        self.vec.as_slice()
    }

    /// See [`String::truncate`].
    #[inline]
    pub fn truncate(&mut self, new_len: usize) {
        if new_len <= self.len() {
            assert!(self.is_char_boundary(new_len));
            self.vec.truncate(new_len)
        }
    }

    /// See [`String::pop`].
    ///
    /// ```
    /// # use java_string::SmallJavaString;
    ///
    /// let mut str = SmallJavaString::from("Hello World!");
    /// assert_eq!(str.pop().unwrap(), '!');
    /// assert_eq!(str, "Hello World");
    ///
    /// let mut str = SmallJavaString::from("東京");
    /// assert_eq!(str.pop().unwrap(), '京');
    /// assert_eq!(str, "東");
    ///
    /// assert!(SmallJavaString::new().pop().is_none());
    /// ```
    #[inline]
    pub fn pop(&mut self) -> Option<JavaCodePoint> {
        let ch = self.chars().next_back()?;
        let newlen = self.len() - ch.len_utf8();
        unsafe { self.vec.set_len(newlen) };
        Some(ch)
    }

    /// See [`String::remove`].
    ///
    /// ```
    /// # use java_string::SmallJavaString;
    ///
    /// let mut str = SmallJavaString::from("Hello World!");
    /// assert_eq!(str.remove(5), ' ');
    /// assert_eq!(str, "HelloWorld!");
    ///
    /// let mut str = SmallJavaString::from("Hello 🦀 World!");
    /// assert_eq!(str.remove(6), '🦀');
    /// assert_eq!(str, "Hello  World!");
    /// ```
    /// ```should_panic
    /// # use java_string::SmallJavaString;
    /// // Should panic
    /// SmallJavaString::new().remove(0);
    /// ```
    /// ```should_panic
    /// # use java_string::SmallJavaString;
    /// // Should panic
    /// SmallJavaString::from("🦀").remove(1);
    /// ```
    #[inline]
    pub fn remove(&mut self, idx: usize) -> JavaCodePoint {
        let Some(ch) = self[idx..].chars().next() else {
            panic!("cannot remove a char from the end of a string")
        };

        let next = idx + ch.len_utf8();
        let len = self.len();
        unsafe {
            ptr::copy(
                self.vec.as_ptr().add(next),
                self.vec.to_mut_slice().as_mut_ptr().add(idx),
                len - next,
            );
            self.vec.set_len(len - (next - idx))
        };
        ch
    }

    /// See [`String::retain`].
    ///
    /// ```
    /// # use java_string::{JavaCodePoint, SmallJavaString};
    ///
    /// let mut str = SmallJavaString::from("Hello 🦀 World!");
    /// str.retain(|ch| !ch.is_ascii_uppercase());
    /// assert_eq!(str, "ello 🦀 orld!");
    /// str.retain(JavaCodePoint::is_ascii);
    /// assert_eq!(str, "ello  orld!");
    /// ```
    #[inline]
    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(JavaCodePoint) -> bool,
    {
        struct SetLenOnDrop<'a> {
            s: &'a mut SmallJavaString,
            idx: usize,
            del_bytes: usize,
        }

        impl Drop for SetLenOnDrop<'_> {
            #[inline]
            fn drop(&mut self) {
                let new_len = self.idx - self.del_bytes;
                debug_assert!(new_len <= self.s.len());
                unsafe { self.s.vec.set_len(new_len) };
            }
        }

        let len = self.len();
        let mut guard = SetLenOnDrop {
            s: self,
            idx: 0,
            del_bytes: 0,
        };

        while guard.idx < len {
            // SAFETY: `guard.idx` is positive-or-zero and less that len so the
            // `get_unchecked` is in bound. `self` is valid UTF-8 like string
            // and the returned slice starts at a unicode code point so the
            // `Chars` always return one character.
            let ch = unsafe {
                guard
                    .s
                    .get_unchecked(guard.idx..len)
                    .chars()
                    .next()
                    .unwrap_unchecked()
            };
            let ch_len = ch.len_utf8();

            if !f(ch) {
                guard.del_bytes += ch_len;
            } else if guard.del_bytes > 0 {
                // SAFETY: `guard.idx` is in bound and `guard.del_bytes` represent the number of
                // bytes that are erased from the string so the resulting `guard.idx -
                // guard.del_bytes` always represent a valid unicode code point.
                //
                // `guard.del_bytes` >= `ch.len_utf8()`, so taking a slice with `ch.len_utf8()`
                // len is safe.
                ch.encode_semi_utf8(unsafe {
                    slice::from_raw_parts_mut(
                        guard.s.as_mut_ptr().add(guard.idx - guard.del_bytes),
                        ch.len_utf8(),
                    )
                });
            }

            // Point idx to the next char
            guard.idx += ch_len;
        }

        drop(guard);
    }

    /// See [`String::insert`].
    ///
    /// ```
    /// # use java_string::SmallJavaString;
    /// let mut s = SmallJavaString::from("foo");
    /// s.insert(3, 'a');
    /// s.insert(4, 'r');
    /// s.insert(3, 'b');
    /// assert_eq!(s, "foobar");
    /// ```
    #[inline]
    pub fn insert(&mut self, idx: usize, ch: char) {
        assert!(self.is_char_boundary(idx));
        let mut bits = [0; 4];
        let bits = ch.encode_utf8(&mut bits).as_bytes();

        unsafe {
            self.insert_bytes(idx, bits);
        }
    }

    /// See [`String::insert`].
    #[inline]
    pub fn insert_java(&mut self, idx: usize, ch: JavaCodePoint) {
        assert!(self.is_char_boundary(idx));
        let mut bits = [0; 4];
        let bits = ch.encode_semi_utf8(&mut bits);

        unsafe {
            self.insert_bytes(idx, bits);
        }
    }

    #[inline]
    unsafe fn insert_bytes(&mut self, idx: usize, bytes: &[u8]) {
        let len = self.len();
        let amt = bytes.len();
        self.vec.reserve(amt);

        unsafe {
            ptr::copy(
                self.vec.as_ptr().add(idx),
                self.vec.to_mut_slice().as_mut_ptr().add(idx + amt),
                len - idx,
            );
            ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                self.vec.to_mut_slice().as_mut_ptr().add(idx),
                amt,
            );
            self.vec.set_len(len + amt);
        }
    }

    /// See [`String::insert_str`].
    ///
    /// ```
    /// # use java_string::SmallJavaString;
    /// let mut s = SmallJavaString::from("bar");
    /// s.insert_str(0, "foo");
    /// assert_eq!(s, "foobar");
    /// ```
    #[inline]
    pub fn insert_str(&mut self, idx: usize, string: &str) {
        assert!(self.is_char_boundary(idx));

        unsafe {
            self.insert_bytes(idx, string.as_bytes());
        }
    }

    /// See [`String::insert_str`].
    pub fn insert_java_str(&mut self, idx: usize, string: &JavaStr) {
        assert!(self.is_char_boundary(idx));

        unsafe {
            self.insert_bytes(idx, string.as_bytes());
        }
    }

    /// See [`String::as_mut_vec`].
    ///
    /// # Safety
    ///
    /// The returned `Vec` must not have invalid UTF-8 written to it, besides
    /// surrogate pairs.
    #[inline]
    pub const unsafe fn as_mut_bytes(&mut self) -> &mut LocalHipBytes<'static> {
        &mut self.vec
    }

    /// See [`String::len`].
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.vec.len()
    }

    /// See [`String::is_empty`].
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// See [`String::split_off`].
    ///
    /// ```
    /// # use java_string::SmallJavaString;
    /// let mut hello = SmallJavaString::from("Hello World!");
    /// let world = hello.split_off(6);
    /// assert_eq!(hello, "Hello ");
    /// assert_eq!(world, "World!");
    /// ```
    /// ```should_panic
    /// # use java_string::SmallJavaString;
    /// let mut s = SmallJavaString::from("🦀");
    /// // Should panic
    /// let _ = s.split_off(1);
    /// ```
    #[inline]
    #[must_use]
    pub fn split_off(&mut self, at: usize) -> SmallJavaString {
        assert!(self.is_char_boundary(at));
        let other = self.vec.split_off(at);
        unsafe { SmallJavaString::from_semi_utf8_unchecked(other) }
    }

    /// See [`String::clear`].
    #[inline]
    pub fn clear(&mut self) {
        self.vec.clear();
    }

    /// See [`String::drain`].
    ///
    /// ```
    /// # use java_string::SmallJavaString;
    ///
    /// let mut s = SmallJavaString::from("α is alpha, β is beta");
    /// let beta_offset = s.find('β').unwrap_or(s.len());
    ///
    /// // Remove the range up until the β from the string
    /// let t: SmallJavaString = s.drain(..beta_offset).collect();
    /// assert_eq!(t, "α is alpha, ");
    /// assert_eq!(s, "β is beta");
    ///
    /// // A full range clears the string, like `clear()` does
    /// s.drain(..);
    /// assert_eq!(s, "");
    /// ```
    #[inline]
    pub fn drain<R>(&mut self, range: R) -> SmallDrain<'_>
    where
        R: RangeBounds<usize>,
    {
        // Memory safety: see String::drain
        let Range { start, end } = to_range_checked(range, ..self.len());
        assert!(self.is_char_boundary(start));
        assert!(self.is_char_boundary(end));

        // Take out two simultaneous borrows. The &mut String won't be accessed
        // until iteration is over, in Drop.
        let self_ptr = self as *mut _;
        // SAFETY: `to_range_checked` and `is_char_boundary` do the appropriate bounds
        // checks.
        let chars_iter = unsafe { self.get_unchecked(start..end) }.chars();

        SmallDrain {
            start,
            end,
            iter: chars_iter,
            string: self_ptr,
        }
    }

    /// See [`String::replace_range`].
    ///
    /// ```
    /// # use java_string::SmallJavaString;
    ///
    /// let mut s = SmallJavaString::from("α is alpha, β is beta");
    /// let beta_offset = s.find('β').unwrap_or(s.len());
    ///
    /// // Replace the range up until the β from the string
    /// s.replace_range(..beta_offset, "Α is capital alpha; ");
    /// assert_eq!(s, "Α is capital alpha; β is beta");
    /// ```
    /// ```should_panic
    /// # use java_string::SmallJavaString;
    /// let mut s = SmallJavaString::from("α is alpha, β is beta");
    /// // Should panic
    /// s.replace_range(..1, "Α is capital alpha; ");
    /// ```
    pub fn replace_range<R>(&mut self, range: R, replace_with: &str)
    where
        R: RangeBounds<usize>,
    {
        self.replace_range_java(range, JavaStr::from_str(replace_with))
    }

    /// See [`String::replace_range`].
    pub fn replace_range_java<R>(&mut self, range: R, replace_with: &JavaStr)
    where
        R: RangeBounds<usize>,
    {
        let start = range.start_bound();
        match start {
            Bound::Included(&n) => assert!(self.is_char_boundary(n)),
            Bound::Excluded(&n) => assert!(self.is_char_boundary(n + 1)),
            Bound::Unbounded => {}
        };
        let end = range.end_bound();
        match end {
            Bound::Included(&n) => assert!(self.is_char_boundary(n + 1)),
            Bound::Excluded(&n) => assert!(self.is_char_boundary(n)),
            Bound::Unbounded => {}
        };

        unsafe { self.as_mut_bytes() }.splice((start, end), replace_with.bytes());
    }

    /// See [`String::leak`].
    #[inline]
    pub fn leak<'a>(self) -> &'a mut JavaStr {
        let slice = self.vec.leak();
        unsafe { JavaStr::from_semi_utf8_unchecked_mut(slice) }
    }
}

impl Add<&str> for SmallJavaString {
    type Output = SmallJavaString;

    #[inline]
    fn add(mut self, rhs: &str) -> Self::Output {
        self.push_str(rhs);
        self
    }
}

impl Add<&JavaStr> for SmallJavaString {
    type Output = SmallJavaString;

    #[inline]
    fn add(mut self, rhs: &JavaStr) -> Self::Output {
        self.push_java_str(rhs);
        self
    }
}

impl Add<&SmallJavaStr> for SmallJavaString {
    type Output = SmallJavaString;

    #[inline]
    fn add(mut self, rhs: &SmallJavaStr) -> Self::Output {
        self.push_java_str(rhs);
        self
    }
}

impl AddAssign<&str> for SmallJavaString {
    #[inline]
    fn add_assign(&mut self, rhs: &str) {
        self.push_str(rhs);
    }
}

impl AddAssign<&JavaStr> for SmallJavaString {
    #[inline]
    fn add_assign(&mut self, rhs: &JavaStr) {
        self.push_java_str(rhs);
    }
}

impl AddAssign<&SmallJavaStr> for SmallJavaString {
    #[inline]
    fn add_assign(&mut self, rhs: &SmallJavaStr) {
        self.push_java_str(rhs);
    }
}

impl AsMut<JavaStr> for SmallJavaString {
    #[inline]
    fn as_mut(&mut self) -> &mut JavaStr {
        self.as_mut_java_str()
    }
}

impl AsRef<[u8]> for SmallJavaString {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl AsRef<JavaStr> for SmallJavaString {
    #[inline]
    fn as_ref(&self) -> &JavaStr {
        self.as_java_str()
    }
}

impl Borrow<JavaStr> for SmallJavaString {
    #[inline]
    fn borrow(&self) -> &JavaStr {
        self.as_java_str()
    }
}

impl BorrowMut<JavaStr> for SmallJavaString {
    #[inline]
    fn borrow_mut(&mut self) -> &mut JavaStr {
        self.as_mut_java_str()
    }
}

impl AsRef<SmallJavaStr> for SmallJavaString {
    #[inline]
    fn as_ref(&self) -> &SmallJavaStr {
        self.as_java_str()
    }
}

impl Borrow<SmallJavaStr> for SmallJavaString {
    #[inline]
    fn borrow(&self) -> &SmallJavaStr {
        self.as_java_str()
    }
}

impl BorrowMut<SmallJavaStr> for SmallJavaString {
    #[inline]
    fn borrow_mut(&mut self) -> &mut SmallJavaStr {
        self.as_mut_java_str()
    }
}

impl Clone for SmallJavaString {
    #[inline]
    fn clone(&self) -> Self {
        SmallJavaString {
            vec: self.vec.clone(),
        }
    }

    #[inline]
    fn clone_from(&mut self, source: &Self) {
        self.vec.clone_from(&source.vec)
    }
}

impl Debug for SmallJavaString {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        Debug::fmt(&**self, f)
    }
}

impl Deref for SmallJavaString {
    type Target = JavaStr;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_java_str()
    }
}

impl DerefMut for SmallJavaString {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.as_mut_java_str()
    }
}

impl Display for SmallJavaString {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        Display::fmt(&**self, f)
    }
}

impl Extend<char> for SmallJavaString {
    fn extend<T: IntoIterator<Item = char>>(&mut self, iter: T) {
        let iterator = iter.into_iter();
        let (lower_bound, _) = iterator.size_hint();
        self.reserve(lower_bound);
        iterator.for_each(move |c| self.push(c));
    }
}

impl Extend<JavaCodePoint> for SmallJavaString {
    fn extend<T: IntoIterator<Item = JavaCodePoint>>(&mut self, iter: T) {
        let iterator = iter.into_iter();
        let (lower_bound, _) = iterator.size_hint();
        self.reserve(lower_bound);
        iterator.for_each(move |c| self.push_java(c));
    }
}

impl Extend<String> for SmallJavaString {
    fn extend<T: IntoIterator<Item = String>>(&mut self, iter: T) {
        iter.into_iter().for_each(move |s| self.push_str(&s));
    }
}

impl Extend<SmallJavaString> for SmallJavaString {
    fn extend<T: IntoIterator<Item = SmallJavaString>>(&mut self, iter: T) {
        iter.into_iter().for_each(move |s| self.push_java_str(&s));
    }
}

impl Extend<JavaString> for SmallJavaString {
    fn extend<T: IntoIterator<Item = JavaString>>(&mut self, iter: T) {
        iter.into_iter().for_each(move |s| self.push_java_str(&s));
    }
}

impl<'a> Extend<&'a char> for SmallJavaString {
    fn extend<T: IntoIterator<Item = &'a char>>(&mut self, iter: T) {
        self.extend(iter.into_iter().copied())
    }
}

impl<'a> Extend<&'a JavaCodePoint> for SmallJavaString {
    fn extend<T: IntoIterator<Item = &'a JavaCodePoint>>(&mut self, iter: T) {
        self.extend(iter.into_iter().copied())
    }
}

impl<'a> Extend<&'a str> for SmallJavaString {
    fn extend<T: IntoIterator<Item = &'a str>>(&mut self, iter: T) {
        iter.into_iter().for_each(move |s| self.push_str(s));
    }
}

impl<'a> Extend<&'a JavaStr> for SmallJavaString {
    fn extend<T: IntoIterator<Item = &'a JavaStr>>(&mut self, iter: T) {
        iter.into_iter().for_each(move |s| self.push_java_str(s));
    }
}

impl Extend<Box<str>> for SmallJavaString {
    fn extend<T: IntoIterator<Item = Box<str>>>(&mut self, iter: T) {
        iter.into_iter().for_each(move |s| self.push_str(&s));
    }
}

impl Extend<Box<JavaStr>> for SmallJavaString {
    fn extend<T: IntoIterator<Item = Box<JavaStr>>>(&mut self, iter: T) {
        iter.into_iter().for_each(move |s| self.push_java_str(&s));
    }
}

impl<'a> Extend<Cow<'a, str>> for SmallJavaString {
    fn extend<T: IntoIterator<Item = Cow<'a, str>>>(&mut self, iter: T) {
        iter.into_iter().for_each(move |s| self.push_str(&s));
    }
}

impl<'a> Extend<Cow<'a, JavaStr>> for SmallJavaString {
    fn extend<T: IntoIterator<Item = Cow<'a, JavaStr>>>(&mut self, iter: T) {
        iter.into_iter().for_each(move |s| self.push_java_str(&s));
    }
}

impl From<String> for SmallJavaString {
    #[inline]
    fn from(value: String) -> Self {
        unsafe {
            // SAFETY: value is valid UTF-8
            SmallJavaString::from_semi_utf8_unchecked(value.into())
        }
    }
}

impl From<&String> for SmallJavaString {
    #[inline]
    fn from(value: &String) -> Self {
        Self::from(value.clone())
    }
}

impl From<&SmallJavaString> for SmallJavaString {
    #[inline]
    fn from(value: &SmallJavaString) -> Self {
        value.clone()
    }
}

impl From<&mut str> for SmallJavaString {
    #[inline]
    fn from(value: &mut str) -> Self {
        Self::from(&*value)
    }
}

impl From<&str> for SmallJavaString {
    #[inline]
    fn from(value: &str) -> Self {
        Self::from(value.to_owned())
    }
}

impl From<&mut JavaStr> for SmallJavaString {
    #[inline]
    fn from(value: &mut JavaStr) -> Self {
        Self::from(&*value)
    }
}

impl From<&JavaStr> for SmallJavaString {
    #[inline]
    fn from(value: &JavaStr) -> Self {
        unsafe { SmallJavaString::from_semi_utf8_unchecked(value.as_bytes().into()) }
    }
}

impl From<Box<str>> for SmallJavaString {
    #[inline]
    fn from(value: Box<str>) -> Self {
        Self::from(value.into_string())
    }
}

impl<'a> From<Cow<'a, str>> for SmallJavaString {
    #[inline]
    fn from(value: Cow<'a, str>) -> Self {
        Self::from(value.into_owned())
    }
}

impl<'a> From<Cow<'a, JavaStr>> for SmallJavaString {
    #[inline]
    fn from(value: Cow<'a, JavaStr>) -> Self {
        unsafe { SmallJavaString::from_semi_utf8_unchecked(value.as_bytes().into()) }
    }
}

impl From<SmallJavaString> for Cow<'_, SmallJavaStr> {
    #[inline]
    fn from(value: SmallJavaString) -> Self {
        Cow::Owned(value)
    }
}

impl From<SmallJavaString> for LocalHipBytes<'static> {
    #[inline]
    fn from(value: SmallJavaString) -> Self {
        value.into_bytes()
    }
}

impl From<char> for SmallJavaString {
    #[inline]
    fn from(value: char) -> Self {
        Self::from(value.encode_utf8(&mut [0; 4]))
    }
}

impl From<JavaCodePoint> for SmallJavaString {
    #[inline]
    fn from(value: JavaCodePoint) -> Self {
        unsafe {
            // SAFETY: we're encoding into semi-valid UTF-8
            SmallJavaString::from_semi_utf8_unchecked(value.encode_semi_utf8(&mut [0; 4]).into())
        }
    }
}

impl TryFrom<LocalHipBytes<'static>> for SmallJavaString {
    type Error = FromUtf8Error;

    #[inline]
    fn try_from(value: LocalHipBytes<'static>) -> Result<Self, Self::Error> {
        SmallJavaString::from_semi_utf8(value)
    }
}

impl TryFrom<SmallJavaString> for String {
    type Error = Utf8Error;

    #[inline]
    fn try_from(value: SmallJavaString) -> Result<Self, Self::Error> {
        value.into_string()
    }
}

impl FromIterator<char> for SmallJavaString {
    #[inline]
    fn from_iter<T: IntoIterator<Item = char>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl<'a> FromIterator<&'a char> for SmallJavaString {
    #[inline]
    fn from_iter<T: IntoIterator<Item = &'a char>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl FromIterator<JavaCodePoint> for SmallJavaString {
    #[inline]
    fn from_iter<T: IntoIterator<Item = JavaCodePoint>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl<'a> FromIterator<&'a JavaCodePoint> for SmallJavaString {
    #[inline]
    fn from_iter<T: IntoIterator<Item = &'a JavaCodePoint>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl<'a> FromIterator<&'a str> for SmallJavaString {
    #[inline]
    fn from_iter<T: IntoIterator<Item = &'a str>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl<'a> FromIterator<&'a JavaStr> for SmallJavaString {
    #[inline]
    fn from_iter<T: IntoIterator<Item = &'a JavaStr>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl FromIterator<String> for SmallJavaString {
    fn from_iter<T: IntoIterator<Item = String>>(iter: T) -> Self {
        let mut iterator = iter.into_iter();

        match iterator.next() {
            None => SmallJavaString::new(),
            Some(buf) => {
                let mut buf = SmallJavaString::from(buf);
                buf.extend(iterator);
                buf
            }
        }
    }
}

impl FromIterator<SmallJavaString> for SmallJavaString {
    fn from_iter<T: IntoIterator<Item = SmallJavaString>>(iter: T) -> Self {
        let mut iterator = iter.into_iter();

        match iterator.next() {
            None => SmallJavaString::new(),
            Some(mut buf) => {
                buf.extend(iterator);
                buf
            }
        }
    }
}

impl FromIterator<JavaString> for SmallJavaString {
    fn from_iter<T: IntoIterator<Item = JavaString>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl FromIterator<Box<str>> for SmallJavaString {
    #[inline]
    fn from_iter<T: IntoIterator<Item = Box<str>>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl FromIterator<Box<JavaStr>> for SmallJavaString {
    #[inline]
    fn from_iter<T: IntoIterator<Item = Box<JavaStr>>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl<'a> FromIterator<Cow<'a, str>> for SmallJavaString {
    #[inline]
    fn from_iter<T: IntoIterator<Item = Cow<'a, str>>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl<'a> FromIterator<Cow<'a, JavaStr>> for SmallJavaString {
    #[inline]
    fn from_iter<T: IntoIterator<Item = Cow<'a, JavaStr>>>(iter: T) -> Self {
        let mut buf = SmallJavaString::new();
        buf.extend(iter);
        buf
    }
}

impl FromStr for SmallJavaString {
    type Err = Infallible;

    #[inline]
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::from(s))
    }
}

impl Hash for SmallJavaString {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        (**self).hash(state)
    }
}

impl Index<Range<usize>> for SmallJavaString {
    type Output = JavaStr;

    #[inline]
    fn index(&self, index: Range<usize>) -> &Self::Output {
        &self[..][index]
    }
}

impl Index<RangeFrom<usize>> for SmallJavaString {
    type Output = JavaStr;

    #[inline]
    fn index(&self, index: RangeFrom<usize>) -> &Self::Output {
        &self[..][index]
    }
}

impl Index<RangeFull> for SmallJavaString {
    type Output = JavaStr;

    #[inline]
    fn index(&self, _index: RangeFull) -> &Self::Output {
        self.as_java_str()
    }
}

impl Index<RangeInclusive<usize>> for SmallJavaString {
    type Output = JavaStr;

    #[inline]
    fn index(&self, index: RangeInclusive<usize>) -> &Self::Output {
        &self[..][index]
    }
}

impl Index<RangeTo<usize>> for SmallJavaString {
    type Output = JavaStr;

    #[inline]
    fn index(&self, index: RangeTo<usize>) -> &Self::Output {
        &self[..][index]
    }
}

impl Index<RangeToInclusive<usize>> for SmallJavaString {
    type Output = JavaStr;

    #[inline]
    fn index(&self, index: RangeToInclusive<usize>) -> &Self::Output {
        &self[..][index]
    }
}

impl IndexMut<Range<usize>> for SmallJavaString {
    #[inline]
    fn index_mut(&mut self, index: Range<usize>) -> &mut Self::Output {
        &mut self[..][index]
    }
}

impl IndexMut<RangeFrom<usize>> for SmallJavaString {
    #[inline]
    fn index_mut(&mut self, index: RangeFrom<usize>) -> &mut Self::Output {
        &mut self[..][index]
    }
}

impl IndexMut<RangeFull> for SmallJavaString {
    #[inline]
    fn index_mut(&mut self, _index: RangeFull) -> &mut Self::Output {
        self.as_mut_java_str()
    }
}

impl IndexMut<RangeInclusive<usize>> for SmallJavaString {
    #[inline]
    fn index_mut(&mut self, index: RangeInclusive<usize>) -> &mut Self::Output {
        &mut self[..][index]
    }
}

impl IndexMut<RangeTo<usize>> for SmallJavaString {
    #[inline]
    fn index_mut(&mut self, index: RangeTo<usize>) -> &mut Self::Output {
        &mut self[..][index]
    }
}

impl IndexMut<RangeToInclusive<usize>> for SmallJavaString {
    #[inline]
    fn index_mut(&mut self, index: RangeToInclusive<usize>) -> &mut Self::Output {
        &mut self[..][index]
    }
}

impl PartialEq<str> for SmallJavaString {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self[..] == other
    }
}

impl PartialEq<SmallJavaString> for str {
    #[inline]
    fn eq(&self, other: &SmallJavaString) -> bool {
        self == other[..]
    }
}

impl<'a> PartialEq<&'a str> for SmallJavaString {
    #[inline]
    fn eq(&self, other: &&'a str) -> bool {
        self == *other
    }
}

impl PartialEq<SmallJavaString> for &str {
    #[inline]
    fn eq(&self, other: &SmallJavaString) -> bool {
        *self == other
    }
}

impl PartialEq<String> for SmallJavaString {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        &self[..] == other
    }
}

impl PartialEq<SmallJavaString> for String {
    #[inline]
    fn eq(&self, other: &SmallJavaString) -> bool {
        self == &other[..]
    }
}

impl PartialEq<JavaStr> for SmallJavaString {
    #[inline]
    fn eq(&self, other: &JavaStr) -> bool {
        self[..] == other
    }
}

impl<'a> PartialEq<&'a JavaStr> for SmallJavaString {
    #[inline]
    fn eq(&self, other: &&'a JavaStr) -> bool {
        self == *other
    }
}

impl<'a> PartialEq<Cow<'a, str>> for SmallJavaString {
    #[inline]
    fn eq(&self, other: &Cow<'a, str>) -> bool {
        &self[..] == other
    }
}

impl PartialEq<SmallJavaString> for Cow<'_, str> {
    #[inline]
    fn eq(&self, other: &SmallJavaString) -> bool {
        self == &other[..]
    }
}

impl<'a> PartialEq<Cow<'a, JavaStr>> for SmallJavaString {
    #[inline]
    fn eq(&self, other: &Cow<'a, JavaStr>) -> bool {
        &self[..] == other
    }
}

impl<'a> PartialEq<Cow<'a, SmallJavaStr>> for SmallJavaString {
    #[inline]
    fn eq(&self, other: &Cow<'a, SmallJavaStr>) -> bool {
        self[..] == ***other
    }
}

impl<'a> PartialEq<Cow<'a, SmallJavaStr>> for SmallJavaStr {
    #[inline]
    fn eq(&self, other: &Cow<'a, SmallJavaStr>) -> bool {
        self[..] == ***other
    }
}

impl<'a> PartialEq<SmallJavaStr> for Cow<'a, SmallJavaStr> {
    #[inline]
    fn eq(&self, other: &SmallJavaStr) -> bool {
        other == self
    }
}

impl<'a> PartialEq<Cow<'a, SmallJavaStr>> for &'a SmallJavaStr {
    #[inline]
    fn eq(&self, other: &Cow<'a, SmallJavaStr>) -> bool {
        *self == other
    }
}

impl<'a> PartialEq<&'a SmallJavaStr> for Cow<'a, SmallJavaStr> {
    #[inline]
    fn eq(&self, other: &&'a SmallJavaStr) -> bool {
        *other == self
    }
}

impl<'a> PartialEq<Cow<'a, SmallJavaStr>> for &'a JavaStr {
    #[inline]
    fn eq(&self, other: &Cow<'a, SmallJavaStr>) -> bool {
        **self == ***other
    }
}

impl<'a> PartialEq<&'a JavaStr> for Cow<'a, SmallJavaStr> {
    #[inline]
    fn eq(&self, other: &&'a JavaStr) -> bool {
        other == self
    }
}

impl PartialEq<JavaString> for Cow<'_, SmallJavaStr> {
    #[inline]
    fn eq(&self, other: &JavaString) -> bool {
        ***self == other[..]
    }
}

impl PartialEq<SmallJavaString> for Cow<'_, JavaStr> {
    #[inline]
    fn eq(&self, other: &SmallJavaString) -> bool {
        self == &other[..]
    }
}

impl PartialEq<SmallJavaString> for Cow<'_, SmallJavaStr> {
    #[inline]
    fn eq(&self, other: &SmallJavaString) -> bool {
        ***self == other[..]
    }
}

impl Write for SmallJavaString {
    #[inline]
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.push_str(s);
        Ok(())
    }

    #[inline]
    fn write_char(&mut self, c: char) -> std::fmt::Result {
        self.push(c);
        Ok(())
    }
}

pub struct SmallDrain<'a> {
    string: *mut SmallJavaString,
    start: usize,
    end: usize,
    iter: Chars<'a>,
}

impl Debug for SmallDrain<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Drain").field(&self.as_str()).finish()
    }
}

unsafe impl Sync for SmallDrain<'_> {}
unsafe impl Send for SmallDrain<'_> {}

impl Drop for SmallDrain<'_> {
    #[inline]
    fn drop(&mut self) {
        unsafe {
            // Use Vec::drain. "Reaffirm" the bounds checks to avoid
            // panic code being inserted again.
            let self_vec = (*self.string).as_mut_bytes();
            if self.start <= self.end && self.end <= self_vec.len() {
                self_vec.drain(self.start..self.end);
            }
        }
    }
}

impl AsRef<JavaStr> for SmallDrain<'_> {
    #[inline]
    fn as_ref(&self) -> &JavaStr {
        self.as_str()
    }
}

impl AsRef<[u8]> for SmallDrain<'_> {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.as_str().as_bytes()
    }
}

impl SmallDrain<'_> {
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &JavaStr {
        self.iter.as_str()
    }
}

impl Iterator for SmallDrain<'_> {
    type Item = JavaCodePoint;

    #[inline]
    fn next(&mut self) -> Option<JavaCodePoint> {
        self.iter.next()
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.iter.size_hint()
    }

    #[inline]
    fn last(mut self) -> Option<JavaCodePoint> {
        self.next_back()
    }
}

impl DoubleEndedIterator for SmallDrain<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.iter.next_back()
    }
}

impl FusedIterator for SmallDrain<'_> {}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
pub struct SmallJavaStr(JavaStr);

impl Deref for SmallJavaStr {
    type Target = JavaStr;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for SmallJavaStr {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<'a> From<&'a JavaStr> for &'a SmallJavaStr {
    #[inline]
    fn from(value: &'a JavaStr) -> Self {
        unsafe { std::mem::transmute(value) }
    }
}

impl<'a> From<&'a mut JavaStr> for &'a mut SmallJavaStr {
    #[inline]
    fn from(value: &'a mut JavaStr) -> Self {
        unsafe { std::mem::transmute(value) }
    }
}

impl<'a> From<&'a str> for &'a SmallJavaStr {
    #[inline]
    fn from(value: &'a str) -> Self {
        JavaStr::from_str(value).into()
    }
}

impl<'a> From<&'a JavaStr> for Cow<'a, SmallJavaStr> {
    #[inline]
    fn from(value: &'a JavaStr) -> Self {
        Cow::Borrowed(value.into())
    }
}

impl<'a> From<&'a SmallJavaStr> for Cow<'a, SmallJavaStr> {
    #[inline]
    fn from(value: &'a SmallJavaStr) -> Self {
        Cow::Borrowed(value)
    }
}

impl ToOwned for SmallJavaStr {
    type Owned = SmallJavaString;

    #[inline]
    fn to_owned(&self) -> Self::Owned {
        unsafe { SmallJavaString::from_semi_utf8_unchecked(self.0.inner.into()) }
    }
}

impl Debug for SmallJavaStr {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, f)
    }
}
