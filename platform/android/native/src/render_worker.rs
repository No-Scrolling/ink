//! The UI keeps coalescing input while the worker owns the only surface. A
//! second scene is never copied or queued behind one that is still rendering.
use ink_core::Scene;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};

pub(crate) struct RenderWorker<S, R> {
    jobs: SyncSender<(S, Box<Scene>)>,
    completed: Receiver<(S, R, Box<Scene>)>,
    snapshot: Option<Box<Scene>>,
    busy: bool,
}

impl<S: Send + 'static, R: Send + 'static> RenderWorker<S, R> {
    pub fn start(draw: fn(&mut S, &Scene) -> R, ready: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (jobs, frames) = mpsc::sync_channel::<(S, Box<Scene>)>(1);
        let (results, completed) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("Ink Render".into())
            .spawn(move || {
                while let Ok((mut surface, scene)) = frames.recv() {
                    let result = draw(&mut surface, &scene);
                    if results.send((surface, result, scene)).is_err() {
                        break;
                    }
                    ready();
                }
            })?;
        Ok(Self {
            jobs,
            completed,
            snapshot: None,
            busy: false,
        })
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    #[cfg(target_os = "android")]
    pub fn discard_snapshot(&mut self) {
        self.snapshot = None;
    }

    pub fn submit(&mut self, surface: &mut Option<S>, scene: &Scene) -> bool {
        if self.busy {
            return false;
        }
        let Some(owned) = surface.take() else {
            return false;
        };
        // One worker belongs to one engine. Between revisions only the scroll
        // transform and scrollbar fade change, just as in the renderer.
        let snapshot = match self.snapshot.take() {
            Some(mut saved)
                if saved.revision == scene.revision
                    && saved.image_revision == scene.image_revision =>
            {
                saved.scroll_offset = scene.scroll_offset;
                saved.scroll_bar_alpha = scene.scroll_bar_alpha;
                saved
            }
            Some(mut saved) => {
                *saved = Scene {
                    quads: reuse(&mut saved.quads, &scene.quads),
                    lines: reuse(&mut saved.lines, &scene.lines),
                    text: reuse(&mut saved.text, &scene.text),
                    masks: reuse(&mut saved.masks, &scene.masks),
                    images: reuse(&mut saved.images, &scene.images),
                    preloaded_images: reuse(&mut saved.preloaded_images, &scene.preloaded_images),
                    ..*scene
                };
                saved
            }
            None => Box::new(scene.clone()),
        };
        if let Err(error) = self.jobs.try_send((owned, snapshot)) {
            let (owned, _) = match error {
                TrySendError::Full(job) | TrySendError::Disconnected(job) => job,
            };
            *surface = Some(owned);
            return false;
        }
        self.busy = true;
        true
    }

    /// Only surface teardown waits. The worker never needs the engine lock.
    pub fn receive(&mut self, wait: bool) -> Result<Option<(S, R)>, mpsc::RecvError> {
        if !self.busy {
            return Ok(None);
        }
        let result = if wait {
            self.completed.recv()
        } else {
            match self.completed.try_recv() {
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => Err(mpsc::RecvError),
                Ok(frame) => Ok(frame),
            }
        };
        self.busy = false;
        let (surface, result, snapshot) = result?;
        self.snapshot = Some(snapshot);
        Ok(Some((surface, result)))
    }
}

fn reuse<T: Clone>(saved: &mut Vec<T>, current: &Vec<T>) -> Vec<T> {
    saved.clone_from(current);
    std::mem::take(saved)
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn input_can_change_while_drawing_without_queuing_stale_scenes() {
        let (release, gate) = mpsc::channel();
        let (ready, wake) = mpsc::channel();
        let mut worker = RenderWorker::start(|gate: &mut Receiver<()>, scene| {
            gate.recv_timeout(Duration::from_secs(5)).unwrap();
            scene.scroll_offset
        }, move || ready.send(()).unwrap())
        .unwrap();
        let mut surface = Some(gate);
        let mut scene = Scene {
            scroll_offset: 12.0,
            ..Scene::default()
        };
        assert!(worker.submit(&mut surface, &scene));
        assert!(surface.is_none());
        scene.scroll_offset = 36.0;
        assert!(!worker.submit(&mut surface, &scene));
        assert!(worker.receive(false).unwrap().is_none());
        assert!(worker.busy());
        release.send(()).unwrap();
        wake.recv_timeout(Duration::from_secs(5)).unwrap();
        let (returned, offset) = worker.receive(false).unwrap().expect("wake must follow publication");
        assert_eq!(offset, 12.0);
        assert!(!worker.busy());

        scene.scroll_offset = 84.0;
        surface = Some(returned);
        assert!(worker.submit(&mut surface, &scene));
        release.send(()).unwrap();
        let (_, offset) = worker.receive(true).unwrap().unwrap();
        wake.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(wake.try_recv().is_err());
        assert_eq!(offset, 84.0);
        assert!(worker.receive(false).unwrap().is_none());
    }

    #[test]
    fn changed_frames_replace_geometry_and_keep_the_snapshot_storage() {
        use ink_core::{Colour, Quad, Rect};

        let mut worker = RenderWorker::start(|_: &mut (), scene| {
            (scene.quads.as_ptr() as usize, scene.clone())
        }, || {}).unwrap();
        let mut surface = Some(());
        let rect = Rect { x: 0., y: 0., width: 96., height: 96. };
        let quad = Quad { rect, clip: rect, colour: Colour::WHITE, scrolling: false };
        let mut scene = Scene { revision: 1, quads: vec![quad; 3], ..Scene::default() };
        assert!(worker.submit(&mut surface, &scene));
        let (returned, (storage, _)) = worker.receive(true).unwrap().unwrap();
        surface = Some(returned);
        scene.quads.pop();
        scene.quads[0].rect.x = 40.;
        scene.light = true;
        scene.revision += 1;
        assert!(worker.submit(&mut surface, &scene));
        let (_, (next_storage, rendered)) = worker.receive(true).unwrap().unwrap();
        assert_eq!(rendered, scene);
        assert_eq!(next_storage, storage);
    }

    #[test]
    fn glyph_install_on_the_caller_survives_the_next_worker_frame() {
        use crate::AttachedSurface;
        use ink_core::{Colour, Rect, TextAlign, TextRun};
        use ink_renderer_vulkan::{RenderOutcome, Renderer};

        let mut worker = RenderWorker::start(|surface: &mut AttachedSurface, scene| {
            surface.renderer.render(scene).unwrap()
        }, || {})
        .unwrap();
        let mut surface = Some(AttachedSurface {
            renderer: Renderer::offscreen(96, 96).unwrap(),
        });
        let rect = Rect {
            x: 10.,
            y: 48.,
            width: 64.,
            height: 32.,
        };
        let mut scene = Scene {
            revision: 1,
            width: 96,
            height: 96,
            text: vec![TextRun {
                text: "🙂".into(),
                rect,
                clip: rect,
                font_size: 24.,
                colour: Colour::WHITE,
                align: TextAlign::Start,
                scrolling: true,
                style: Default::default(),
            }],
            ..Scene::default()
        };
        assert!(worker.submit(&mut surface, &scene));
        let (mut returned, result) = worker.receive(true).unwrap().unwrap();
        let RenderOutcome::NeedsSystemGlyph(request) = result else {
            panic!("{result:?}")
        };
        assert_eq!(request.grapheme, "🙂");
        assert_eq!(request.pixel_size, 24);
        returned
            .renderer
            .install_system_glyph(request.id, Some(&[255, 0, 0, 255].repeat(24 * 24)))
            .unwrap();

        surface = Some(returned);
        scene.scroll_offset = 32.;
        assert!(worker.submit(&mut surface, &scene));
        let (mut returned, result) = worker.receive(true).unwrap().unwrap();
        assert!(matches!(result, RenderOutcome::Presented));
        let pixels = returned.renderer.pixels().unwrap();
        let pixel = |x: usize, y: usize| &pixels[(y * 96 + x) * 4..][..4];
        assert_eq!(pixel(22, 32), &[255, 0, 0, 255]);
        assert_eq!(pixel(22, 64), &[0, 0, 0, 255]);
    }
}
