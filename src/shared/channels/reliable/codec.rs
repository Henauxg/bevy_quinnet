use std::io::{self, Cursor};

use bytes::{Buf, BufMut, Bytes, BytesMut};
use tokio_util::codec::{Decoder, Encoder};

use crate::shared::channels::PROTOCOL_HEADER_LEN;

use super::{RELIABLE_FRAME_LENGTH_FIELD_LEN, RELIABLE_FRAME_TOTAL_HEADER_LEN};

#[derive(Debug, Clone, Copy)]
enum DecodeState {
    Head,
    Data(usize),
}

/// An error while encoding or decoding a frame.
#[derive(thiserror::Error, Debug)]
pub enum QuinnetProtocolCodecError {
    #[error("empty frame")]
    EmptyFrame,
    #[error("frame of {len} bytes is over the limit of {max} bytes")]
    FrameTooBig { len: u64, max: usize },
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug)]
pub struct QuinnetProtocolCodecEncoder {
    max_frame_len: usize,
    raw_channel_id: u8,
}

impl QuinnetProtocolCodecEncoder {
    pub fn new(raw_channel_id: u8, max_frame_len: usize) -> Self {
        Self {
            raw_channel_id,
            max_frame_len,
        }
    }
}

impl Encoder<Bytes> for QuinnetProtocolCodecEncoder {
    type Error = QuinnetProtocolCodecError;

    fn encode(&mut self, frame: Bytes, dst: &mut BytesMut) -> Result<(), Self::Error> {
        if frame.len() > self.max_frame_len {
            return Err(QuinnetProtocolCodecError::FrameTooBig {
                len: frame.len() as u64,
                max: self.max_frame_len,
            });
        }

        // Reserve capacity in the destination buffer to fit the frame and header fields.
        dst.reserve(RELIABLE_FRAME_TOTAL_HEADER_LEN + frame.len());
        // Header
        dst.put_uint(
            PROTOCOL_HEADER_LEN as u64 + frame.len() as u64,
            RELIABLE_FRAME_LENGTH_FIELD_LEN,
        );
        dst.put_u8(self.raw_channel_id);

        // Write the frame to the buffer
        dst.extend_from_slice(&frame[..]);

        Ok(())
    }
}

#[derive(Debug)]
pub struct QuinnetProtocolCodecDecoder {
    // Read state
    state: DecodeState,
    // Maximum frame length
    max_frame_len: usize,
}

impl QuinnetProtocolCodecDecoder {
    pub fn new(max_frame_len: usize) -> Self {
        Self {
            max_frame_len,
            state: DecodeState::Head,
        }
    }

    fn decode_head(
        &mut self,
        src: &mut BytesMut,
    ) -> Result<Option<usize>, QuinnetProtocolCodecError> {
        if src.len() < RELIABLE_FRAME_TOTAL_HEADER_LEN {
            // Not enough data
            return Ok(None);
        }

        let payload_length = {
            let mut src = Cursor::new(&mut *src);

            let payload_length = src.get_uint(RELIABLE_FRAME_LENGTH_FIELD_LEN);

            // This length includes the channel id, `max_frame_len` does not.
            if payload_length < PROTOCOL_HEADER_LEN as u64 {
                return Err(QuinnetProtocolCodecError::EmptyFrame);
            }
            if payload_length > (PROTOCOL_HEADER_LEN + self.max_frame_len) as u64 {
                return Err(QuinnetProtocolCodecError::FrameTooBig {
                    len: payload_length - PROTOCOL_HEADER_LEN as u64,
                    max: self.max_frame_len,
                });
            }

            // The check above ensures there is no overflow
            payload_length as usize
        };

        // src.advance(self.builder.get_num_skip());
        src.advance(RELIABLE_FRAME_LENGTH_FIELD_LEN);

        // Don't reserve `payload_length` here: the peer could announce large frames without sending them.
        // The buffer grows as data is received.
        Ok(Some(payload_length))
    }

    fn decode_data(&self, payload_length: usize, src: &mut BytesMut) -> Option<BytesMut> {
        // At this point, the buffer has already had the required capacity
        // reserved. All there is to do is read.
        if src.len() < payload_length {
            return None;
        }

        Some(src.split_to(payload_length))
    }
}

impl Decoder for QuinnetProtocolCodecDecoder {
    type Item = BytesMut;
    type Error = QuinnetProtocolCodecError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<BytesMut>, Self::Error> {
        let payload_length = match self.state {
            DecodeState::Head => match self.decode_head(src)? {
                Some(payload_length) => {
                    self.state = DecodeState::Data(payload_length);
                    payload_length
                }
                None => return Ok(None),
            },
            DecodeState::Data(payload_length) => payload_length,
        };

        match self.decode_data(payload_length, src) {
            Some(data) => {
                // Update the decode state
                self.state = DecodeState::Head;

                // Make sure the buffer has enough space to read the next head
                src.reserve(RELIABLE_FRAME_TOTAL_HEADER_LEN.saturating_sub(src.len()));

                Ok(Some(data))
            }
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_does_not_reserve_the_announced_payload() {
        let mut decoder = QuinnetProtocolCodecDecoder::new(8 * 1024 * 1024);
        // Announces an 8 MiB frame on channel 0.
        let mut src = BytesMut::from(&[0x00, 0x80, 0x00, 0x00, 0][..]);
        assert!(decoder.decode(&mut src).unwrap().is_none());
        assert!(src.capacity() < 1024);
    }
}
