use std::time::Duration;

use async_trait::async_trait;
use tokio::{
    io::AsyncRead,
    time::{Instant, timeout_at},
};
use tokio_stream::StreamExt as _;
use tokio_util::bytes::Bytes;

use crate::prelude::*;

#[async_trait]
pub trait FramedRecv {
    /// Updates the limit checked when decoding a frame header, including headers already buffered.
    /// A frame whose header has already been decoded keeps its previously accepted length.
    fn set_max_frame_length(&mut self, max_frame_length: usize);

    /// Makes a receive fail with `ErrorKind::Timeout` when no frame arrives within `timeout` of the last received frame, counting from now.
    /// The local node's sends do not extend it. Without a timeout, a receive waits indefinitely.
    fn set_idle_timeout(&mut self, timeout: Duration);

    async fn recv(&mut self) -> Result<Bytes>;
}

struct IdleTimeout {
    timeout: Duration,
    /// When the last frame was received, or when the timeout was set if none was received since.
    last_received_at: Instant,
}

pub struct FramedReceiver<T>
where
    T: AsyncRead + Unpin,
{
    framed: tokio_util::codec::FramedRead<T, tokio_util::codec::LengthDelimitedCodec>,
    idle_timeout: Option<IdleTimeout>,
}

#[allow(unused)]
impl<T> FramedReceiver<T>
where
    T: AsyncRead + Unpin,
{
    pub fn new(stream: T, max_frame_length: usize) -> Self {
        let codec = tokio_util::codec::LengthDelimitedCodec::builder()
            .max_frame_length(max_frame_length)
            .little_endian()
            .new_codec();
        let framed = tokio_util::codec::FramedRead::new(stream, codec);
        Self { framed, idle_timeout: None }
    }

    pub fn into_inner(self) -> T {
        self.framed.into_inner()
    }

    /// Updates the limit checked when decoding a frame header, including headers already buffered.
    /// A frame whose header has already been decoded keeps its previously accepted length.
    pub fn set_max_frame_length(&mut self, max_frame_length: usize) {
        self.framed.decoder_mut().set_max_frame_length(max_frame_length);
    }

    /// A frame codec reports an over-limit frame as invalid data, which is the peer's fault unlike a reset or a close.
    fn classify(error: std::io::Error) -> Error {
        if error.kind() == std::io::ErrorKind::InvalidData {
            return Error::from_error(error, ErrorKind::InvalidFormat).with_message("received frame is invalid");
        }
        error.into()
    }
}

#[async_trait]
impl<T> FramedRecv for FramedReceiver<T>
where
    T: AsyncRead + Send + Unpin,
{
    fn set_max_frame_length(&mut self, max_frame_length: usize) {
        FramedReceiver::set_max_frame_length(self, max_frame_length);
    }

    fn set_idle_timeout(&mut self, timeout: Duration) {
        self.idle_timeout = Some(IdleTimeout {
            timeout,
            last_received_at: Instant::now(),
        });
    }

    async fn recv(&mut self) -> Result<Bytes> {
        let next = self.framed.next();
        let frame = match &self.idle_timeout {
            None => next.await,
            Some(idle) => timeout_at(idle.last_received_at + idle.timeout, next)
                .await
                .map_err(|e| Error::from_error(e, ErrorKind::Timeout).with_message("no frame arrived within the idle timeout"))?,
        };
        let frame = frame.ok_or_else(|| Error::new(ErrorKind::EndOfStream))?.map_err(Self::classify)?;
        if let Some(idle) = &mut self.idle_timeout {
            idle.last_received_at = Instant::now();
        }
        Ok(frame.freeze())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use testresult::TestResult;
    use tokio::{io::AsyncWriteExt as _, sync::Mutex};

    use super::*;

    #[tokio::test]
    async fn rejects_frame_over_limit() {
        let mut receiver = FramedReceiver::new(&b"\x05\x00\x00\x00hello"[..], 4);

        let error = receiver.recv().await.expect_err("an over-limit frame fails");
        assert_eq!(error.kind(), &ErrorKind::InvalidFormat);
    }

    #[tokio::test]
    async fn raised_limit_accepts_buffered_frame_through_trait_object() -> TestResult {
        let mut receiver = FramedReceiver::new(&b"\x04\x00\x00\x00test\x05\x00\x00\x00hello"[..], 4);
        assert_eq!(receiver.recv().await?, Bytes::from_static(b"test"));
        assert_eq!(receiver.framed.read_buffer().as_ref(), b"\x05\x00\x00\x00hello");

        let receiver: Arc<Mutex<dyn FramedRecv + Send + Unpin>> = Arc::new(Mutex::new(receiver));
        let mut receiver = receiver.lock().await;
        receiver.set_max_frame_length(5);
        assert_eq!(receiver.recv().await?, Bytes::from_static(b"hello"));

        Ok(())
    }

    #[tokio::test]
    async fn lowered_limit_rejects_buffered_frame() -> TestResult {
        let mut receiver = FramedReceiver::new(&b"\x05\x00\x00\x00hello\x05\x00\x00\x00world"[..], 5);
        assert_eq!(receiver.recv().await?, Bytes::from_static(b"hello"));
        assert_eq!(receiver.framed.read_buffer().as_ref(), b"\x05\x00\x00\x00world");

        receiver.set_max_frame_length(4);
        assert!(receiver.recv().await.is_err());

        Ok(())
    }

    #[tokio::test]
    async fn lowered_limit_preserves_frame_with_decoded_header() -> TestResult {
        let (mut writer, reader) = tokio::io::duplex(64);
        let mut receiver = FramedReceiver::new(reader, 5);
        writer.write_all(b"\x05\x00\x00\x00he").await?;
        {
            let mut recv = Box::pin(receiver.recv());
            assert!(futures_util::poll!(&mut recv).is_pending());
        }
        assert_eq!(receiver.framed.read_buffer().as_ref(), b"he");

        receiver.set_max_frame_length(4);
        writer.write_all(b"llo\x05\x00\x00\x00world").await?;
        assert_eq!(receiver.recv().await?, Bytes::from_static(b"hello"));
        assert!(receiver.recv().await.is_err());

        Ok(())
    }

    #[tokio::test]
    async fn silent_peer_fails_at_the_deadline() -> TestResult {
        let (_writer, reader) = tokio::io::duplex(64);
        let mut receiver = FramedReceiver::new(reader, 16);
        let started = tokio::time::Instant::now();
        receiver.set_idle_timeout(Duration::from_millis(100));

        let error = receiver.recv().await.expect_err("a silent peer fails");
        assert_eq!(error.kind(), &ErrorKind::Timeout);
        assert!(started.elapsed() >= Duration::from_millis(100));

        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn deadline_counts_from_the_last_received_frame_not_from_the_call() -> TestResult {
        let (mut writer, reader) = tokio::io::duplex(64);
        let mut receiver = FramedReceiver::new(reader, 16);
        receiver.set_idle_timeout(Duration::from_millis(300));

        writer.write_all(b"\x01\x00\x00\x00a").await?;
        assert_eq!(receiver.recv().await?, Bytes::from_static(b"a"));

        // The time spent before the call counts, because the clock restarted at the received frame and not at the call.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let started = tokio::time::Instant::now();
        assert!(receiver.recv().await.is_err());
        assert!(started.elapsed() < Duration::from_millis(200));

        Ok(())
    }

    #[tokio::test]
    async fn without_a_timeout_the_receive_waits_for_data() -> TestResult {
        let (mut writer, reader) = tokio::io::duplex(64);
        let mut receiver = FramedReceiver::new(reader, 16);

        let send = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            writer.write_all(b"\x01\x00\x00\x00a").await
        });
        assert_eq!(receiver.recv().await?, Bytes::from_static(b"a"));
        send.await??;

        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn a_received_frame_restarts_the_deadline() -> TestResult {
        let (mut writer, reader) = tokio::io::duplex(64);
        let mut receiver = FramedReceiver::new(reader, 16);
        receiver.set_idle_timeout(Duration::from_millis(300));

        for _ in 0..3 {
            tokio::time::sleep(Duration::from_millis(150)).await;
            writer.write_all(b"\x01\x00\x00\x00a").await?;
            assert_eq!(receiver.recv().await?, Bytes::from_static(b"a"));
        }

        // A frame that is already available is received even past the deadline, so only a silent peer shows that the last frame restarted the clock.
        let started = tokio::time::Instant::now();
        let error = receiver.recv().await.expect_err("a silent peer fails");
        assert_eq!(error.kind(), &ErrorKind::Timeout);
        assert!(started.elapsed() >= Duration::from_millis(300));

        Ok(())
    }

    #[tokio::test]
    async fn a_timeout_reported_by_the_transport_is_an_io_error() {
        let reader = tokio_util::io::StreamReader::new(tokio_stream::once(Err::<Bytes, _>(std::io::Error::from(std::io::ErrorKind::TimedOut))));
        let mut receiver = FramedReceiver::new(reader, 16);
        receiver.set_idle_timeout(Duration::from_secs(60));

        let error = receiver.recv().await.expect_err("a transport failure fails the receive");
        assert_eq!(error.kind(), &ErrorKind::IoError);
    }
}
