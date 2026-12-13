/// Text written ahead of the pieces cut from it.
#[derive(Default)]
pub struct Cutter {
    pending: String,
    // Byte offset of what `pending` has not yet handed out.
    start: usize,
    // `pending[start..]`'s length in UTF-16 code units.
    units: usize,
}

pub fn units(text: &str) -> usize {
    if text.is_ascii() {
        text.len()
    } else {
        text.encode_utf16().count()
    }
}

impl Cutter {
    /// The next piece: `size` UTF-16 code units, one fewer where a surrogate
    /// pair would straddle its end, or what is left at the end; none past it.
    /// `advance` writes more text, false once there is none.
    pub fn next<E>(
        &mut self,
        size: usize,
        mut advance: impl FnMut(&mut String) -> Result<bool, E>,
    ) -> Result<Option<String>, E> {
        let size = size.max(2);
        while self.units <= size {
            self.pending.drain(..self.start);
            self.start = 0;
            let before = self.pending.len();
            if !advance(&mut self.pending)? {
                if self.pending.is_empty() {
                    return Ok(None);
                }
                self.units = 0;
                return Ok(Some(std::mem::take(&mut self.pending)));
            }
            self.units += units(&self.pending[before..]);
        }
        let left = &self.pending[self.start..];
        let (cut, taken) = if left.len() == self.units {
            (size, size)
        } else {
            let mut taken = 0;
            let cut = left
                .char_indices()
                .find(|&(_, c)| {
                    if taken + c.len_utf16() > size {
                        return true;
                    }
                    taken += c.len_utf16();
                    false
                })
                .map_or(left.len(), |(at, _)| at);
            (cut, taken)
        };
        let piece = left[..cut].to_owned();
        self.start += cut;
        self.units -= taken;
        Ok(Some(piece))
    }

    /// The whole text left.
    pub fn rest<E>(
        &mut self,
        mut advance: impl FnMut(&mut String) -> Result<bool, E>,
    ) -> Result<String, E> {
        while advance(&mut self.pending)? {}
        self.units = 0;
        self.pending.drain(..std::mem::take(&mut self.start));
        Ok(std::mem::take(&mut self.pending))
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use super::Cutter;

    fn pieces(lines: &[&str], size: usize) -> Vec<String> {
        let mut cutter = Cutter::default();
        let mut lines = lines.iter();
        let mut pieces = Vec::new();
        while let Some(piece) = cutter
            .next::<Infallible>(size, |out| {
                Ok(lines.next().map(|line| out.push_str(line)).is_some())
            })
            .unwrap()
        {
            pieces.push(piece);
        }
        pieces
    }

    #[test]
    fn cuts_utf16_units_without_splitting_a_pair() {
        assert_eq!(pieces(&["ab\u{1F600}cd"], 3), ["ab", "\u{1F600}c", "d"]);
        assert_eq!(
            pieces(&["é", "\u{1F600}x", "yz"], 2),
            ["é", "\u{1F600}", "xy", "z"]
        );
        assert_eq!(pieces(&["abcde", "f"], 2), ["ab", "cd", "ef"]);
    }
}
