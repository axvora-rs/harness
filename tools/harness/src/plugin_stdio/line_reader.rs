//! Bounded line parsing for untrusted plugin stdout.

use std::io::BufRead;

/// Maximum bytes accepted for one plugin stdout line, excluding its newline.
pub(super) const MAX_PLUGIN_LINE_BYTES: usize = 1024 * 1024;
/// Backpressure bound for complete plugin lines waiting for their consumer.
pub(super) const MAX_QUEUED_PLUGIN_LINES: usize = 16;

#[derive(Debug, Eq, PartialEq)]
pub(super) enum LineReadError {
    Io,
    InvalidUtf8,
    TooLarge,
}

pub(super) fn read_line(
    reader: &mut impl BufRead,
    limit: usize,
) -> Result<Option<String>, LineReadError> {
    let mut line = Vec::with_capacity(limit.min(8 * 1024));
    loop {
        let available = reader.fill_buf().map_err(|_| LineReadError::Io)?;
        if available.is_empty() {
            if line.is_empty() {
                return Ok(None);
            }
            return String::from_utf8(line)
                .map(Some)
                .map_err(|_| LineReadError::InvalidUtf8);
        }

        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.unwrap_or(available.len());
        if line.len().saturating_add(take) > limit {
            return Err(LineReadError::TooLarge);
        }
        line.extend_from_slice(&available[..take]);
        let consumed = if newline.is_some() { take + 1 } else { take };
        reader.consume(consumed);
        if newline.is_some() {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return String::from_utf8(line)
                .map(Some)
                .map_err(|_| LineReadError::InvalidUtf8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn reads_bounded_lines_and_accepts_final_line_without_newline() {
        let mut reader = Cursor::new(b"ok\r\nlast".to_vec());
        assert_eq!(read_line(&mut reader, 4), Ok(Some("ok".to_owned())));
        assert_eq!(read_line(&mut reader, 4), Ok(Some("last".to_owned())));
        assert_eq!(read_line(&mut reader, 4), Ok(None));
    }

    #[test]
    fn rejects_line_over_limit_without_accumulating_the_rest() {
        let mut reader = Cursor::new(b"12345\nignored".to_vec());
        assert!(matches!(
            read_line(&mut reader, 4),
            Err(LineReadError::TooLarge)
        ));
    }

    #[test]
    fn rejects_invalid_utf8() {
        let mut reader = Cursor::new(vec![0xff, b'\n']);
        assert!(matches!(
            read_line(&mut reader, 4),
            Err(LineReadError::InvalidUtf8)
        ));
    }
}
