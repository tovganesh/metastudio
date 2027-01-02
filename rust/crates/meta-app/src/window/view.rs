//! The molecule, and what the mouse and keyboard do with it.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, EventFilter, Key, PointerButton, Pos2, Rect, Response, Sense, Stroke,
    TextStyle,
};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use meta_view::glam::Vec2;
use meta_view::{Camera, Renderer, Scene};

use super::{Action, theme};
use crate::{Command, Loaded, Picking, Session};

/// An arrow key turns as far as dragging by this part of the height.
const KEY_TURN: f32 = 1.0 / 24.0;
const KEY_ZOOM: f32 = 1.15;

pub(super) struct View {
    graphics: Option<Graphics>,
    /// Where a box was started with Shift.
    corner: Option<Pos2>,
}

struct Graphics {
    state: RenderState,
    renderer: Renderer,
    /// The scene that the renderer has.
    scene: Option<Arc<Scene>>,
    drawn: Option<(egui::TextureId, Drawn)>,
}

/// What decides how the drawn picture looks, besides the scene.
#[derive(Clone, Copy, PartialEq)]
struct Drawn {
    camera: Camera,
    size: [u32; 2],
    white: bool,
}

impl View {
    pub fn new(graphics: Option<RenderState>) -> Self {
        let graphics = graphics.map(|state| Graphics {
            renderer: Renderer::new(&state.device, &state.queue),
            state,
            scene: None,
            drawn: None,
        });
        Self {
            graphics,
            corner: None,
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        white: bool,
        actions: &mut Vec<Action>,
    ) {
        let rect = ui.available_rect_before_wrap();
        let [r, g, b] = theme::background(white).map(|c| (c * 255.0).round() as u8);
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(r, g, b));
        let (Some(loaded), Some(scene)) = (session.current(), session.scene()) else {
            let text = match session.is_busy() {
                Some(name) => format!("Reading {name}…"),
                None if session.selected().is_some() => "This molecule cannot be read.".into(),
                None => "Open a molecule file to see it here.".into(),
            };
            write(ui, rect.center(), &text);
            return;
        };
        let id = ui.scope_id().with("view");
        let response = ui.interact(rect, id, Sense::click_and_drag());
        describe(ui, &response, session, loaded);
        if let Some(graphics) = &mut self.graphics {
            graphics.show(ui, rect, scene, loaded.camera, white);
        } else {
            let text = "There is no usable graphics, so molecules are not drawn.";
            write(ui, rect.center(), text);
        }
        if response.has_focus() {
            let stroke = Stroke::new(1.5, ui.visuals().hyperlink_color);
            let inside = egui::StrokeKind::Inside;
            ui.painter().rect_stroke(rect, 0.0, stroke, inside);
        }

        let mut camera = loaded.camera;
        self.mouse(ui, &response, scene, &mut camera, actions);
        keyboard(ui, &response, loaded, &mut camera, actions);
        if camera != loaded.camera {
            actions.push(Action::Run(Command::SetCamera(camera)));
        }
    }

    fn mouse(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        scene: &Scene,
        camera: &mut Camera,
        actions: &mut Vec<Action>,
    ) {
        let rect = response.rect;
        let size = Vec2::new(rect.width(), rect.height());
        let inside = |p: Pos2| Vec2::new(p.x - rect.min.x, p.y - rect.min.y);
        let shift = ui.input(|input| input.modifiers.shift);
        let mut pick = |picking| actions.push(Action::Run(Command::Pick(picking)));
        if response.clicked() || response.drag_started() {
            response.request_focus();
        }

        if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            match camera.atom_at(scene, inside(at), size) {
                Some(atom) if shift => pick(Picking::Toggle(atom)),
                Some(atom) => pick(Picking::Only(vec![atom])),
                None if shift => {}
                None => pick(Picking::Clear),
            }
        }

        if response.drag_started_by(PointerButton::Primary) && shift {
            self.corner = ui.input(|input| input.pointer.press_origin());
        }
        let moved = response.drag_delta();
        let moved = Vec2::new(moved.x, moved.y);
        if let (Some(from), Some(to)) = (self.corner, response.interact_pointer_pos()) {
            let stroke = Stroke::new(1.5, ui.visuals().hyperlink_color);
            let middle = egui::StrokeKind::Middle;
            let shape = Rect::from_two_pos(from, to).intersect(rect);
            ui.painter().rect_stroke(shape, 0.0, stroke, middle);
            if response.drag_stopped() {
                let atoms = camera.atoms_in(scene, inside(from), inside(to), size);
                pick(Picking::Add(atoms));
                self.corner = None;
            }
        } else if response.dragged_by(PointerButton::Primary) {
            *camera = camera.dragged(moved, size);
        } else if response.dragged_by(PointerButton::Secondary)
            || response.dragged_by(PointerButton::Middle)
        {
            *camera = camera.moved(moved, size);
        }
        if !response.dragged() && !response.drag_stopped() {
            self.corner = None;
        }

        if let Some(at) = response.hover_pos() {
            let (scrolled, pinched) =
                ui.input(|input| (input.smooth_scroll_delta().y, input.zoom_delta()));
            let factor = (scrolled * 0.003).exp() * pinched;
            if factor != 1.0 {
                *camera = camera.zoomed(factor, inside(at), size);
            }
        }
    }
}

fn keyboard(
    ui: &egui::Ui,
    response: &Response,
    loaded: &Loaded,
    camera: &mut Camera,
    actions: &mut Vec<Action>,
) {
    if !response.has_focus() {
        return;
    }
    // Otherwise the arrows would go to another control. Tab still does.
    let filter = EventFilter {
        tab: false,
        horizontal_arrows: true,
        vertical_arrows: true,
        escape: true,
    };
    ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, filter));
    let size = Vec2::new(response.rect.width(), response.rect.height());
    let step = size.y * KEY_TURN;
    ui.input(|input| {
        for (key, x, y) in [
            (Key::ArrowLeft, -step, 0.0),
            (Key::ArrowRight, step, 0.0),
            (Key::ArrowUp, 0.0, -step),
            (Key::ArrowDown, 0.0, step),
        ] {
            if input.key_pressed(key) {
                *camera = camera.dragged(Vec2::new(x, y), size);
            }
        }
        // The key with the plus sign often needs Shift, and gives an equals sign without.
        if input.key_pressed(Key::Plus) || input.key_pressed(Key::Equals) {
            *camera = camera.zoomed(KEY_ZOOM, size / 2.0, size);
        }
        if input.key_pressed(Key::Minus) {
            *camera = camera.zoomed(1.0 / KEY_ZOOM, size / 2.0, size);
        }
        if input.key_pressed(Key::Escape) && !loaded.picked.is_empty() {
            actions.push(Action::Run(Command::Pick(Picking::Clear)));
        }
    });
}

/// Tells screen readers what is here.
fn describe(ui: &egui::Ui, response: &Response, session: &Session, loaded: &Loaded) {
    let name = session
        .workspace()
        .entry(loaded.id)
        .map(|e| e.name.as_str());
    let text = format!(
        "3D view of {}, {} atoms, {} picked",
        name.unwrap_or_default(),
        loaded.molecule.atoms().len(),
        loaded.picked.len()
    );
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::GraphicsObject);
        node.set_label(text);
    });
}

fn write(ui: &mut egui::Ui, at: Pos2, text: &str) {
    let font = TextStyle::Body.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, ui.visuals().text_color());
    let rect = Align2::CENTER_CENTER.anchor_size(at, galley.size());
    ui.put(
        rect.expand(1.0),
        egui::Label::new(text).extend().selectable(false),
    );
}

impl Graphics {
    fn show(&mut self, ui: &egui::Ui, rect: Rect, scene: &Arc<Scene>, camera: Camera, white: bool) {
        let scale = ui.ctx().pixels_per_point();
        let size = [rect.width(), rect.height()].map(|x| (x * scale).round().max(1.0) as u32);
        let wanted = Drawn {
            camera,
            size,
            white,
        };
        let same_scene = self
            .scene
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, scene));
        let texture = match self.drawn {
            Some((texture, drawn)) if same_scene && drawn == wanted => texture,
            _ => {
                if !same_scene {
                    self.renderer.set_scene(scene);
                    self.scene = Some(Arc::clone(scene));
                }
                self.draw(wanted)
            }
        };
        let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        ui.painter().image(texture, rect, whole, Color32::WHITE);
    }

    fn draw(&mut self, wanted: Drawn) -> egui::TextureId {
        let background = theme::background(wanted.white);
        let view = self
            .renderer
            .draw(0, &wanted.camera, wanted.size, background);
        let device = &self.state.device;
        let nearest = wgpu::FilterMode::Nearest;
        let mut window = self.state.renderer.write();
        let texture = match self.drawn {
            Some((texture, drawn)) => {
                if drawn.size != wanted.size {
                    window.update_egui_texture_from_wgpu_texture(device, view, nearest, texture);
                }
                texture
            }
            None => window.register_native_texture(device, view, nearest),
        };
        self.drawn = Some((texture, wanted));
        texture
    }
}
