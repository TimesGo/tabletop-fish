//! 后台读屏线程。主线程按需提交请求，结果好了再取，画面不会因此卡顿。

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Weak};

use crate::platform::Capture;
use crate::textmap::{Bounds, Rows, TextMap};

struct Request {
    screen: Bounds,
    scale: f64,
    /// 鱼所在的区域，那里看不到底下的内容。
    skip: Bounds,
}

pub struct Scanner {
    requests: Arc<Sender<Request>>,
    results: Receiver<Option<TextMap>>,
    busy: bool,
    map: Option<TextMap>,
}

// 关掉避字、隐藏或切屏时，允许已发出的系统调用返回，不再读取下一条。
struct ActiveRows<'a, R>(&'a mut R, &'a Weak<Sender<Request>>);

impl<R: Rows> Rows for ActiveRows<'_, R> {
    fn rows(&mut self, y: i32, height: i32) -> Option<&[u8]> {
        self.1.upgrade()?;
        self.0.rows(y, height)
    }
}

impl Scanner {
    pub fn new() -> std::io::Result<Self> {
        let (requests, inbox) = channel::<Request>();
        let requests = Arc::new(requests);
        let alive = Arc::downgrade(&requests);
        let (outbox, results) = channel();
        // 主线程丢弃 Scanner 后通道关闭，线程随之结束。
        std::thread::Builder::new()
            .name("scanner".into())
            .spawn(move || {
                let mut capture: Option<(Bounds, Capture)> = None;
                let mut last: Option<TextMap> = None;
                for r in inbox {
                    if alive.upgrade().is_none() {
                        break;
                    }
                    if capture.as_ref().is_none_or(|(b, _)| *b != r.screen) {
                        capture = Capture::new(r.screen).map(|c| (r.screen, c));
                    }
                    let start = std::time::Instant::now();
                    let map = capture.as_mut().and_then(|(_, c)| {
                        c.refresh();
                        TextMap::scan(
                            r.screen,
                            r.scale,
                            r.skip,
                            last.as_ref(),
                            &mut ActiveRows(c, &alive),
                        )
                    });
                    log::debug!(
                        "读屏 {:.0} ms，文字密度 {:?}",
                        start.elapsed().as_secs_f64() * 1e3,
                        map.as_ref()
                            .and_then(|m| m.density(r.screen.map(f64::from)))
                    );
                    last.clone_from(&map);
                    if outbox.send(map).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            requests,
            results,
            busy: false,
            map: None,
        })
    }

    /// 请求重新读屏；上一次还没完成时忽略。
    pub fn request(&mut self, screen: Bounds, scale: f64, skip: Bounds) {
        if !self.busy {
            let request = Request {
                screen,
                scale,
                skip,
            };
            self.busy = self.requests.send(request).is_ok();
        }
    }

    /// 最近一次的结果。
    pub fn map(&mut self) -> Option<&TextMap> {
        while let Ok(map) = self.results.try_recv() {
            self.busy = false;
            self.map = map;
        }
        self.map.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_the_scanner_stops_queued_and_partial_reads() {
        struct Source {
            owner: Option<Arc<Sender<Request>>>,
            reads: usize,
        }
        impl Rows for Source {
            fn rows(&mut self, _: i32, _: i32) -> Option<&[u8]> {
                self.reads += 1;
                self.owner.take(); // 第一条读取期间切屏或关闭避字。
                Some(&[0; 16 * 16 * 4])
            }
        }
        for queued in [false, true] {
            let owner = Arc::new(channel().0);
            let alive = Arc::downgrade(&owner);
            let mut source = Source {
                owner: (!queued).then_some(owner),
                reads: 0,
            };
            let result = TextMap::scan(
                [0, 0, 16, 64],
                1.0,
                [0; 4],
                None,
                &mut ActiveRows(&mut source, &alive),
            );
            assert_eq!(source.reads, usize::from(!queued));
            assert!(result.is_none());
        }
    }
}
