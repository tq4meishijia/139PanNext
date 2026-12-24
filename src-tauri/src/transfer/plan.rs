use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, ReadBuf};
use tokio::sync::watch;

use crate::types::TransferSettings;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartSpec {
    pub part_number: u32,
    pub part_size: u64,
    pub offset: u64,
}

pub fn part_size_threshold(size: u64) -> u64 {
    if size > 30 * 1024 * 1024 * 1024 { 512 * 1024 * 1024 } else { 100 * 1024 * 1024 }
}

pub fn plan_parts(size: u64) -> Vec<PartSpec> {
    let part_size = part_size_threshold(size);
    let mut parts = Vec::new();
    let mut offset: u64 = 0;
    while offset < size || parts.is_empty() {
        let byte_size = if size == 0 { 0 } else { (size - offset).min(part_size) };
        parts.push(PartSpec {
            part_number: (parts.len() + 1) as u32,
            part_size: byte_size,
            offset,
        });
        offset += byte_size;
        if size == 0 { break; }
    }
    parts
}

pub fn part_spec_to_json(p: &PartSpec) -> serde_json::Value {
    serde_json::json!({
        "partNumber": p.part_number,
        "partSize": p.part_size,
        "parallelHashCtx": {"partOffset": p.offset},
    })
}

/// 令牌桶式限速流包装：每次读取数据后按最新 maxUploadBps 安排下次 poll 前的等待，不阻塞 executor。
pub struct ThrottleReader<R> {
    inner: R,
    settings_rx: watch::Receiver<TransferSettings>,
    inflight: std::sync::Arc<std::sync::atomic::AtomicU64>,
    sleep: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<R: AsyncRead + Unpin> ThrottleReader<R> {
    pub fn new(inner: R, settings_rx: watch::Receiver<TransferSettings>, inflight: std::sync::Arc<std::sync::atomic::AtomicU64>) -> Self {
        Self { inner, settings_rx, inflight, sleep: None }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for ThrottleReader<R> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        if let Some(mut s) = self.sleep.take() {
            if s.as_mut().poll(cx).is_pending() {
                self.sleep = Some(s);
                return Poll::Pending;
            }
        }
        let before = buf.filled().len();
        match Pin::new(&mut self.inner).poll_read(cx, buf) {
            Poll::Ready(Ok(())) => {
                let n = buf.filled().len() - before;
                if n > 0 {
                    self.inflight.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
                    let limit = self.settings_rx.borrow().max_upload_bps;
                    if limit > 0 {
                        let secs = (n as f64 / limit as f64).min(1.0);
                        if secs > 0.0005 {
                            self.sleep = Some(Box::pin(tokio::time::sleep(std::time::Duration::from_secs_f64(secs))));
                        }
                    }
                }
                Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_parts_boundaries() {
        let p0 = plan_parts(0);
        assert_eq!(p0.len(), 1);
        assert_eq!(p0[0].part_size, 0);
        assert_eq!(p0[0].part_number, 1);

        let exact_30g = 30u64 * 1024 * 1024 * 1024;
        assert!(plan_parts(exact_30g).iter().all(|p| p.part_size <= 100 * 1024 * 1024));
        assert_eq!(part_size_threshold(exact_30g), 100 * 1024 * 1024);
        assert_eq!(part_size_threshold(exact_30g + 1), 512 * 1024 * 1024);

        let over = plan_parts(exact_30g + 1);
        assert_eq!(over[0].part_size, 512 * 1024 * 1024);
        assert_eq!(over.last().unwrap().offset + over.last().unwrap().part_size, exact_30g + 1);
        for (i, p) in over.iter().enumerate() {
            assert_eq!(p.part_number as usize, i + 1);
        }
    }
}
