use super::*;
use crate::gpui_model::{ElementEdit, Placement, Target};
use gpui_component::{
    Icon, IconName,
    alert::Alert,
    tab::{Tab as KitTab, TabBar},
};

/// A palette entry; the catalog and its compile checks live in `palette.rs`.
pub(super) type Tool = &'static crate::palette::Item;
/// Drag payload: a new instruction from the element bar or the palette, or an element that
/// is already on the diagram.
#[derive(Clone)]
pub(super) enum DragItem {
    New(Tool),
    Existing { net: usize, target: Target, label: String },
}
impl DragItem {
    pub fn is_condition(&self) -> bool {
        match self {
            Self::New(tool) => tool.is_condition(),
            Self::Existing { target, .. } => matches!(target, Target::Condition(_)),
        }
    }
}
/// The chip that follows the pointer during a drag; padded to the grab point because GPUI
/// draws it at the origin of the dragged element.
struct DragChip {
    label: String,
    offset: Point<Pixels>,
}
impl Render for DragChip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pl(self.offset.x + px(10.)).pt(self.offset.y + px(10.)).child(
            div()
                .px_2()
                .py_1()
                .rounded(px(4.))
                .bg(rgb(ACCENT))
                .text_color(rgb(0xffffff))
                .text_xs()
                .font_family(MONO_FONT)
                .child(self.label.clone()),
        )
    }
}
/// The element whose operands are being typed on the diagram.
#[derive(Clone, PartialEq)]
pub(super) struct InlineEdit {
    program: usize,
    pub net: usize,
    pub target: Target,
    /// IL text when editing began; the edit is dropped if the element changed meanwhile.
    original: String,
}
impl InlineEdit {
    pub fn mnemonic(&self) -> &str {
        split_instruction(&self.original).0
    }
}
/// Element bar above the diagram, in the order PLC IDEs use. Templates name palette items.
const ELEMENT_BAR: &[&[&str]] = &[
    &["LD X0", "LDI X0", "LDP X0", "LDF X0"],
    &["OUT Y0", "SET M0", "RST M0"],
    &["TMR T0 K30", "CNT C0 K5", "LD= D0 K10", "MOV K0 D0"],
];
fn palette_tool(template: &str) -> Option<Tool> {
    crate::palette::ITEMS.iter().find(|i| i.template == template)
}
fn split_instruction(text: &str) -> (&str, &str) {
    let text = text.trim();
    text.split_once(char::is_whitespace)
        .map_or((text, ""), |(op, rest)| (op, rest.trim()))
}
/// Applies text typed over an element: operands only (`X5`, `T0 K50`), or a whole
/// instruction (`LDI X5`) when it has more words than the element has operands.
fn merge_typed(original: &str, typed: &str) -> String {
    let (op, operands) = split_instruction(original);
    let typed = typed.trim();
    if typed.split_whitespace().count() > operands.split_whitespace().count() {
        typed.to_owned()
    } else {
        format!("{op} {typed}")
    }
}
pub(super) struct LadderUi {
    pub editing: Option<InlineEdit>,
    pub inline: Entity<InputState>,
    pub focus: FocusHandle,
    /// Whether the dragged item is a condition; only meaningful while a drag is active.
    pub dragging: Option<bool>,
    pub selection: Option<(usize, Target)>,
    pub placement: Option<Placement>,
    pub tool: Option<Tool>,
    pub instruction: Entity<InputState>,
    pub(super) query: Entity<InputState>,
    pub feedback: Option<String>,
    /// Expanded palette groups (all groups open while searching).
    open_groups: std::collections::BTreeSet<&'static str>,
}
impl LadderUi {
    pub fn new(window: &mut Window, cx: &mut Context<Workbench>) -> Self {
        let instruction = cx.new(|cx| InputState::new(window, cx).default_value("LD X0"));
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Komut ara…")));
        cx.subscribe(&query, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let inline = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&inline, window, |t, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => t.commit_inline(true, window, cx),
            InputEvent::Blur => t.commit_inline(false, window, cx),
            _ => {}
        })
        .detach();
        Self {
            editing: None,
            inline,
            focus: cx.focus_handle(),
            dragging: None,
            selection: None,
            placement: None,
            tool: None,
            instruction,
            query,
            feedback: None,
            open_groups: [tr("Bit mantığı"), tr("Karşılaştırma"), tr("Zamanlayıcı / sayaç")]
                .into_iter()
                .collect(),
        }
    }
}
impl Workbench {
    pub(super) fn ladder_editable(&self) -> bool {
        self.topology_editable()
            && self.project.program_language(self.active_program) == SourceLanguage::Il
            && self
                .view_program()
                .is_some_and(|p| p.graphically_editable())
    }
    fn selected_symbol(&self) -> Option<crate::ladder_plot::Symbol> {
        let (net, target) = self.ladder_ui.selection?;
        crate::ladder_plot::network(self.view_program()?.networks.get(net)?)
            .symbols
            .into_iter()
            .find(|s| s.target == target)
    }
    /// IL text of one element.
    fn element_text(&self, net: usize, target: Target) -> Option<String> {
        crate::gpui_model::element_text(self.view_program()?.networks.get(net)?, target)
    }
    /// Opens the operand box over an element; elements without operands or spanning several
    /// IL lines are edited in the properties panel or the source editor.
    pub(super) fn begin_inline(
        &mut self,
        net: usize,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ladder_editable() {
            return;
        }
        let Some(original) = self.element_text(net, target) else {
            return;
        };
        let operands = split_instruction(&original).1.to_owned();
        if operands.is_empty() || original.contains('\n') {
            return;
        }
        self.ladder_ui.editing =
            Some(InlineEdit { program: self.active_program, net, target, original });
        self.ladder_ui.inline.update(cx, |s, cx| {
            s.set_value(operands, window, cx);
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        cx.notify();
    }
    /// Enter keeps the box open on an error so it can be corrected; leaving the box closes it.
    fn commit_inline(&mut self, enter: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.ladder_ui.editing.take() else {
            return;
        };
        let typed = self.ladder_ui.inline.read(cx).value().to_string();
        let unchanged = self.active_program == edit.program
            && self.element_text(edit.net, edit.target).as_ref() == Some(&edit.original);
        if unchanged && !typed.trim().is_empty() {
            let text = merge_typed(&edit.original, &typed);
            if text != edit.original {
                self.ladder_ui.selection = Some((edit.net, edit.target));
                if !self.element_change(ElementEdit::Replace(text), window, cx) && enter {
                    self.ladder_ui.editing = Some(edit);
                    return;
                }
            }
        }
        if enter {
            window.focus(&self.ladder_ui.focus, cx);
        }
        cx.notify();
    }
    pub(super) fn cancel_inline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ladder_ui.editing = None;
        self.ladder_ui.feedback = None;
        window.focus(&self.ladder_ui.focus, cx);
        cx.notify();
    }
    /// Inserts `tool` next to an element and opens its operand box.
    pub(super) fn insert_at(
        &mut self,
        tool: Tool,
        (net, target): (usize, Target),
        place: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = net;
        self.selected_sync = true;
        self.ladder_ui.selection = Some((net, target));
        self.ladder_ui.tool = Some(tool);
        self.ladder_ui.placement = Some(place);
        self.insert_tool(window, cx);
        self.ladder_ui.tool = None;
        self.ladder_ui.placement = None;
        cx.notify();
    }
    /// End of a network: contacts go after the last condition, outputs below the last output.
    pub(super) fn network_end(&self, net: usize) -> Option<(usize, Target)> {
        let actions = self.view_program()?.networks.get(net)?.actions.len();
        Some((net, Target::Action(actions.saturating_sub(1))))
    }
    /// Element bar and palette double-click: after the selected element, else at the end of
    /// the selected network.
    fn insert_here(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        let at = self
            .ladder_ui
            .selection
            .filter(|(net, _)| *net == self.selected && self.selected_symbol().is_some())
            .or_else(|| self.network_end(self.selected));
        if let Some(at) = at {
            self.insert_at(tool, at, Placement::After, window, cx);
        }
    }
    pub(super) fn ladder_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ladder_ui.editing.is_some() {
            if event.keystroke.key == "escape" {
                self.cancel_inline(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        // Only when the diagram itself has the focus, never while typing elsewhere.
        if !self.ladder_ui.focus.is_focused(window) || event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "delete" | "backspace" => {
                self.delete_selected(window, cx);
            }
            "enter" => {
                if let Some((net, target)) = self.ladder_ui.selection {
                    self.begin_inline(net, target, window, cx);
                }
            }
            "escape" => {
                self.ladder_ui.selection = None;
                self.ladder_ui.placement = None;
                self.ladder_ui.tool = None;
                self.ladder_ui.feedback = None;
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }
    /// Makes a palette row, bar button or diagram element draggable onto the diagram.
    pub(super) fn draggable(
        &self,
        element: Stateful<Div>,
        item: DragItem,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let view = cx.entity();
        element.on_drag(item, move |item, offset, _, cx| {
            let condition = item.is_condition();
            view.update(cx, |t, cx| {
                t.ladder_ui.dragging = Some(condition);
                cx.notify();
            });
            let label = match item {
                DragItem::New(tool) => format!("{}  {}", tool.symbol, tr(tool.name)),
                DragItem::Existing { label, .. } => label.clone(),
            };
            cx.new(|_| DragChip { label, offset })
        })
    }
    pub(super) fn drop_item(
        &mut self,
        item: &DragItem,
        at: (usize, Target),
        place: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ladder_ui.dragging = None;
        match item {
            DragItem::New(tool) => self.insert_at(tool, at, place, window, cx),
            DragItem::Existing { net, target, .. } => {
                let from = (*net, *target);
                if from == at || !self.ladder_editable() {
                    return cx.notify();
                }
                let text = self.project_text();
                let result = self.model_edit(|source, language| {
                    crate::gpui_model::move_element(source, language, from, at, place, &text)
                });
                self.apply_edit(result.map(|(s, at)| (s, Some(at))), false, window, cx);
            }
        }
    }
    /// Everything the project mentions, to find an unused bit.
    fn project_text(&self) -> String {
        serde_json::to_string(&self.project).unwrap_or_default()
    }
    fn model_edit<T>(&self, edit: impl FnOnce(&str, SourceLanguage) -> T) -> T {
        crate::gpui_model::scoped(self.model_compiler(), || {
            edit(self.active_source(), self.project.program_language(self.active_program))
        })
    }
    /// Commits an edited source and selects `at`, or shows why the edit was refused.
    fn apply_edit(
        &mut self,
        result: Result<(String, Option<(usize, Target)>), String>,
        type_operands: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok((source, at)) => {
                self.commit_source(source, SourceLanguage::Il, cx);
                self.ladder_ui.tool = None;
                self.ladder_ui.placement = None;
                self.ladder_ui.feedback = None;
                self.ladder_ui.selection = None;
                let networks = self.view_program().map_or(0, |p| p.networks.len());
                self.selected = self.selected.min(networks.saturating_sub(1));
                self.selected_sync = true;
                if let Some((net, target)) = at {
                    self.select_element(net, target, None, window, cx);
                    if type_operands {
                        self.begin_inline(net, target, window, cx);
                    }
                }
                self.log(tr("Ladder değişikliği derlendi · geri al kullanılabilir."));
            }
            Err(error) => self.ladder_ui.feedback = Some(error),
        }
        cx.notify();
    }
    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((net, target)) = self.ladder_ui.selection.filter(|_| self.ladder_editable())
        else {
            return;
        };
        let text = self.project_text();
        let result = self.model_edit(|source, language| {
            crate::gpui_model::delete_element(source, language, net, target, &text)
        });
        self.apply_edit(result.map(|(s, t)| (s, t.map(|t| (net, t)))), true, window, cx);
    }
    fn delete_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ladder_editable() {
            let net = self.selected;
            let result = self.model_edit(|source, language| {
                crate::gpui_model::remove_network(source, language, net)
            });
            self.apply_edit(result.map(|s| (s, None)), false, window, cx);
        }
    }
    pub(super) fn element_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let editable = self.ladder_editable();
        let has_network = self.view_program().is_some_and(|p| !p.networks.is_empty());
        let on_condition = matches!(self.ladder_ui.selection, Some((_, Target::Condition(_))));
        let divider = || div().w(px(1.)).h(px(20.)).mx_1().bg(rgb(LINE));
        let mut bar = div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL));
        for group in ELEMENT_BAR {
            for tool in group.iter().filter_map(|t| palette_tool(t)) {
                let enabled = editable && has_network;
                let name = tr(tool.name);
                let button = div()
                    .id(SharedString::from(format!("bar-{}", tool.template)))
                    .h(px(28.))
                    .min_w(px(44.))
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .font_family(MONO_FONT)
                    .text_xs()
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(name).build(window, cx)
                    })
                    .child(tool.symbol);
                bar = bar.child(if enabled {
                    self.draggable(button, DragItem::New(tool), cx)
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(0xe3f3f4)).border_color(rgb(ACCENT)))
                        .on_click(cx.listener(move |t, _, w, cx| t.insert_here(tool, w, cx)))
                } else {
                    button.opacity(0.5)
                });
            }
            bar = bar.child(divider());
        }
        bar.child(
            self.button("bar-parallel", tr("Paralel dal"), !editable || !on_condition)
                .tooltip(tr("Seçili kontağa paralel kontak ekle"))
                .on_click(cx.listener(|t, _, w, cx| {
                    if let (Some(at), Some(tool)) = (t.ladder_ui.selection, palette_tool("LD X0")) {
                        t.insert_at(tool, at, Placement::Parallel, w, cx);
                    }
                })),
        )
        .child(
            self.button("bar-network", tr("Yeni ağ"), !editable)
                .on_click(cx.listener(|t, _, _, cx| t.graph_edit(4, cx))),
        )
        .child(
            self.button("bar-delete", tr("Sil"), !editable || self.ladder_ui.selection.is_none())
                .tooltip(tr("Seçili elemanı sil · Delete"))
                .on_click(cx.listener(|t, _, w, cx| {
                    t.delete_selected(w, cx);
                })),
        )
        .child(
            self.button("bar-network-delete", tr("Ağı sil"), !editable || !has_network)
                .tooltip(tr("Seçili ağı açıklamasıyla birlikte sil"))
                .on_click(cx.listener(|t, _, w, cx| t.delete_network(w, cx))),
        )
        .into_any_element()
    }
    pub(super) fn select_element(
        &mut self,
        net: usize,
        target: Target,
        placement: Option<Placement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = net;
        self.selected_sync = true;
        self.ladder_ui.selection = Some((net, target));
        self.ladder_ui.placement = placement;
        self.ladder_ui.feedback = None;
        if let Some(text) = self.element_text(net, target) {
            self.ladder_ui
                .instruction
                .update(cx, |s, cx| s.set_value(text, window, cx));
        }
        if placement.is_some() && self.ladder_ui.tool.is_some() && self.ladder_editable() {
            self.insert_tool(window, cx);
        }
        cx.notify();
    }
    /// Returns whether the edit compiled and was applied.
    fn element_change(
        &mut self,
        op: ElementEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.ladder_editable() {
            return false;
        }
        let Some((net, target)) = self.ladder_ui.selection else {
            return false;
        };
        let inserted = !matches!(op, ElementEdit::Replace(_) | ElementEdit::Delete);
        let next = match &op {
            ElementEdit::Replace(_) => Some(target),
            ElementEdit::Delete => None,
            ElementEdit::InsertContact(_, _, place)
            | ElementEdit::InsertCondition(_, place)
            | ElementEdit::InsertAction(_, place) => {
                let condition = !matches!(op, ElementEdit::InsertAction(..));
                self.view_program().and_then(|p| p.networks.get(net)).map(|n| {
                    crate::gpui_model::inserted_target(n, target, condition, *place)
                })
            }
        };
        let compiler = self.model_compiler();
        let edited = crate::gpui_model::scoped(compiler, || {
            crate::gpui_model::edit_element(
                self.active_source(),
                self.project.program_language(self.active_program),
                net,
                target,
                op,
            )
        });
        match edited {
            Ok(source) => {
                self.commit_source(source, SourceLanguage::Il, cx);
                self.ladder_ui.tool = None;
                self.ladder_ui.placement = None;
                self.ladder_ui.feedback = None;
                self.ladder_ui.selection = None;
                if let Some(target) = next {
                    self.select_element(net, target, None, window, cx);
                    if inserted {
                        self.begin_inline(net, target, window, cx);
                    }
                }
                self.log(tr("Ladder değişikliği derlendi · geri al kullanılabilir."));
                true
            }
            Err(error) => {
                self.ladder_ui.feedback = Some(error);
                cx.notify();
                false
            }
        }
    }
    fn insert_tool(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tool) = self.ladder_ui.tool else {
            return;
        };
        let Some(place) = self.ladder_ui.placement else {
            return;
        };
        let op = if tool.is_condition() {
            ElementEdit::InsertCondition(tool.template.into(), place)
        } else {
            ElementEdit::InsertAction(tool.template.into(), place)
        };
        self.element_change(op, window, cx);
    }
    pub(super) fn ladder_palette(&self, cx: &mut Context<Self>) -> AnyElement {
        let editable = self.ladder_editable();
        let tabs = TabBar::new("ladder-tools-tabs")
            .underline()
            .small()
            .selected_index(usize::from(self.ui.watch_mode))
            .child(KitTab::new().label(tr("Komutlar")))
            .child(KitTab::new().label(tr("İzleme")))
            .on_click(cx.listener(|t, i, _, cx| {
                t.ui.watch_mode = *i == 1;
                cx.notify();
            }));
        let mut body = div()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(rgb(PANEL))
            .child(div().p_3().flex_shrink_0().child(tabs));
        if self.ui.watch_mode {
            return body.child(self.inspector_view(cx)).into_any_element();
        }
        let query = self.ladder_ui.query.read(cx).value().to_lowercase();
        let mut tools = div()
            .id("ladder-palette-scroll")
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(Input::new(&self.ladder_ui.query).small());
        let searching = !query.trim().is_empty();
        for &group in crate::palette::GROUPS {
            let items: Vec<Tool> = crate::palette::ITEMS
                .iter()
                .filter(|item| item.group == group)
                .filter(|item| {
                    !searching
                        || format!("{} {} {}", item.symbol, tr(item.name), item.template)
                            .to_lowercase()
                            .contains(query.trim())
                })
                .collect();
            if items.is_empty() {
                continue;
            }
            let open = searching || self.ladder_ui.open_groups.contains(group);
            // Folder header, collapsible like the instruction cards of PLC IDEs.
            tools = tools.child(
                div()
                    .id(SharedString::from(format!("palette-group-{group}")))
                    .mt_2()
                    .px_1()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0xf1f4f7)))
                    .on_click(cx.listener(move |t, _, _, cx| {
                        if !t.ladder_ui.open_groups.remove(group) {
                            t.ladder_ui.open_groups.insert(group);
                        }
                        cx.notify();
                    }))
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(px(14.))
                        .text_color(rgb(MUTED)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child(tr(group).to_uppercase()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(items.len().to_string()),
                    ),
            );
            if !open {
                continue;
            }
            for tool in items {
                // Instruction card row: symbol tile, name, IL mnemonic.
                let active = self.ladder_ui.tool == Some(tool);
                let row = div()
                    .id(SharedString::from(format!("palette-{}", tool.template)))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .h(px(34.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(if active { ACCENT } else { PANEL }))
                    .bg(rgb(if active { 0xe3f3f4 } else { PANEL }))
                    .when(editable, |row| {
                        row.cursor_pointer().hover(|style| style.bg(rgb(0xf1f4f7)))
                    })
                    .when(!editable, |row| row.opacity(0.5))
                    .child(
                        div()
                            .w(px(64.))
                            .h(px(24.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .bg(rgb(if tool.is_condition() {
                                0xeef6f7
                            } else {
                                0xf3f5f8
                            }))
                            .border_1()
                            .border_color(rgb(LINE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .child(tool.symbol),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(tr(tool.name)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .font_family(MONO_FONT)
                            .child(tool.mnemonic()),
                    );
                tools = tools.child(if editable {
                    self.draggable(row, DragItem::New(tool), cx).on_click(cx.listener(move |t, event: &ClickEvent, w, cx| {
                        if event.click_count() == 2 {
                            t.insert_here(tool, w, cx);
                            return;
                        }
                        t.ladder_ui.tool = Some(tool);
                        t.ladder_ui.feedback = None;
                        if t.ladder_ui.placement.is_some() {
                            t.insert_tool(w, cx);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
                } else {
                    row.into_any_element()
                });
            }
        }
        tools=tools.child(div().mt_4().text_xs().text_color(rgb(MUTED)).child(if !editable{tr("Online oturumda komut ekleme kilitli. Eleman seçerek değerlerini izleyebilirsiniz.")}else if self.ladder_ui.tool.is_some(){tr("Komut seçildi. Ladder’daki + noktasına tıklayın veya komutu sürükleyin.")}else{tr("Komutu ladder’a sürükleyin veya çift tıklayın. Adresi değiştirmek için elemana çift tıklayın.")}));
        body = body.child(tools).child(
            div()
                .p_3()
                .border_t_1()
                .border_color(rgb(LINE))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            self.button("network-add", tr("Yeni ağ"), !editable)
                                .icon(IconName::Plus)
                                .on_click(cx.listener(|t, _, _, cx| t.graph_edit(4, cx))),
                        )
                        .child(
                            self.button("network-paste", tr("Yapıştır"), !editable)
                                .tooltip(tr("Panodaki IL ağlarını seçili ağın altına ekle"))
                                .on_click(
                                    cx.listener(|t, _, _, cx| t.network_command("paste", cx)),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            self.button(
                                "element-undo",
                                tr("Geri al"),
                                !editable || self.undo.is_empty(),
                            )
                            .on_click(cx.listener(|t, _, _, cx| t.source_undo(false, cx))),
                        )
                        .child(
                            self.button(
                                "element-redo",
                                tr("Yinele"),
                                !editable || self.redo.is_empty(),
                            )
                            .on_click(cx.listener(|t, _, _, cx| t.source_undo(true, cx))),
                        ),
                ),
        );
        body.into_any_element()
    }
    pub(super) fn ladder_properties(&self, cx: &mut Context<Self>) -> AnyElement {
        let editable = self.ladder_editable();
        let symbol = self.selected_symbol();
        let mut body = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(LINE));
        body = body.child(
            div()
                .h(px(32.))
                .flex_shrink_0()
                .px_3()
                .flex()
                .items_center()
                .justify_between()
                .bg(rgb(0xf5f7fa))
                .border_b_1()
                .border_color(rgb(LINE))
                .child(
                    div().font_weight(FontWeight::SEMIBOLD).child(
                        self.selected_symbol()
                            .map(|s| s.label.clone())
                            .unwrap_or_else(|| tr("Seçili eleman").into()),
                    ),
                )
                .child(Self::heading(
                    self.ladder_ui
                        .selection
                        .map(|(n, _)| tfmt!("Ağ {:02}", "Network {:02}", n + 1))
                        .unwrap_or_else(|| tr("Eleman seçilmedi").into()),
                )),
        );
        let Some(symbol) = symbol else {
            return body
                .child(self.network_comment_editor(cx))
                .into_any_element();
        };
        let mut edit = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(Self::heading(tr("Komut / operandlar")))
            .child(Input::new(&self.ladder_ui.instruction).disabled(!editable))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        self.button("element-apply", tr("Uygula"), !editable)
                            .primary()
                            .on_click(cx.listener(|t, _, w, cx| {
                                let text = t.ladder_ui.instruction.read(cx).value().to_string();
                                t.element_change(ElementEdit::Replace(text), w, cx);
                            })),
                    )
                    .child(
                        self.button("element-delete", tr("Elemanı kaldır"), !editable)
                            .on_click(cx.listener(|t, _, w, cx| {
                                t.delete_selected(w, cx);
                            })),
                    )
                    .child(
                        self.button(
                            "element-parallel",
                            tr("Paralel dal"),
                            !editable || !matches!(symbol.target, Target::Condition(_)),
                        )
                        .on_click(cx.listener(|t, _, w, cx| {
                            t.element_change(
                                ElementEdit::InsertContact(
                                    "X0".parse().unwrap(),
                                    false,
                                    Placement::Parallel,
                                ),
                                w,
                                cx,
                            );
                        })),
                    ),
            );
        if let Some(error) = &self.ladder_ui.feedback {
            edit = edit.child(Alert::error("element-error", error.clone()).small());
        }
        let mut live = div()
            .w(px(265.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .pl_4()
            .border_l_1()
            .border_color(rgb(LINE));
        if let Some(device) = symbol.device {
            live = live
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(device.to_string()),
                        )
                        .child(Self::heading(if self.extra.hardware.is_some() {
                            tr("Fiziksel PLC")
                        } else if self.bridge.is_some() {
                            tr("Simülatör")
                        } else {
                            tr("Yerel simülasyon")
                        })),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(ACCENT))
                                .child(
                                    self.project
                                        .comment(device)
                                        .unwrap_or(tr("Açıklama yok"))
                                        .to_owned(),
                                ),
                        )
                        .child(
                            Button::new("element-comment")
                                .label(tr("Açıklamayı düzenle"))
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(move |t, _, w, cx| {
                                    t.edit_device_comment(device, w, cx)
                                })),
                        ),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_color(rgb(if self.observed_bit(device) == Some(true) {
                            GREEN
                        } else {
                            TEXT
                        }))
                        .child(self.device_value(device)),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            self.button(
                                "selected-watch",
                                tr("İzlemeye ekle"),
                                self.project.watch.contains(&device.to_string()),
                            )
                            .on_click(cx.listener(
                                move |t, _, _, cx| {
                                    let name = device.to_string();
                                    if !t.project.watch.contains(&name) {
                                        t.project.watch.push(name);
                                        t.dirty = true;
                                    }
                                    t.ui.watch_mode = true;
                                    cx.notify();
                                },
                            )),
                        )
                        .when(device.area == Area::X, |row| {
                            row.child(
                                self.button(
                                    "selected-input",
                                    tr("X değiştir"),
                                    self.extra.hardware.is_some()
                                        || (self.bridge.is_some() && !self.running),
                                )
                                .on_click(
                                    cx.listener(move |t, _, _, cx| t.toggle_input(device, cx)),
                                ),
                            )
                        }),
                );
        } else {
            live = live.child(Self::heading(tr("Bu koşulun tek bir cihaz değeri yok.")));
        }
        live = live.child(
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(if self.bridge.is_some() {
                    self.poll_ms
                        .map(|ms| tfmt!("Son okuma: {ms} ms · RUN: {}", "Last read: {ms} ms · RUN: {}", self.running))
                        .unwrap_or_else(|| tr("Henüz veri alınmadı").into())
                } else if editable {
                    tr("Düzenleme RAM’i sıfırlar; kaynak geri alınabilir.").into()
                } else {
                    tr("Düzenleme kilitli · canlı değerler okunuyor.").into()
                }),
        );
        body.child(
            div()
                .id("element-properties-scroll")
                .overflow_y_scroll()
                .flex_1()
                .min_h_0()
                .p_3()
                .flex()
                .gap_4()
                .child(edit)
                .child(live),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: `gpui::test` would shadow the standard `#[test]`.
    use super::{ELEMENT_BAR, ElementEdit, Placement, SourceLanguage, Target, merge_typed, palette_tool, split_instruction};

    #[test]
    fn typed_operands_keep_the_mnemonic_and_whole_instructions_replace_it() {
        assert_eq!(merge_typed("LDI X0", " X5 "), "LDI X5");
        assert_eq!(merge_typed("LD X0", "LDI X5"), "LDI X5");
        assert_eq!(merge_typed("TMR T0 K30", "T1 K50"), "TMR T1 K50");
        assert_eq!(merge_typed("TMR T0 K30", "CNT C0 K5"), "CNT C0 K5");
        assert_eq!(merge_typed("LD= D0 K10", "D2 K7"), "LD= D2 K7");
    }

    #[test]
    fn element_bar_names_palette_items_with_operands() {
        for template in ELEMENT_BAR.iter().copied().flatten() {
            let tool = palette_tool(template).expect(template);
            assert!(!split_instruction(tool.template).1.is_empty());
        }
    }

    /// The placements the drop zones use, applied to one network.
    #[test]
    fn drops_insert_before_after_parallel_and_at_the_end() {
        let edit = |target, op| {
            let il = crate::gpui_model::edit_element(
                "LD X0\nOUT Y0\nEND\n",
                SourceLanguage::Il,
                0,
                target,
                op,
            )
            .unwrap();
            let p = opendvp::plc::compile(&il).unwrap();
            let plot = crate::ladder_plot::network(&p.networks[0]);
            let labels: Vec<_> = plot.symbols.iter().map(|s| s.label.clone()).collect();
            (labels.join(","), plot.symbols[0].y == plot.symbols[1].y)
        };
        let contact = |place| ElementEdit::InsertCondition("LD X5".into(), place);
        let first = Target::Condition(0);
        assert_eq!(edit(first, contact(Placement::Before)), ("X5,X0,Y0".into(), true));
        assert_eq!(edit(first, contact(Placement::After)), ("X0,X5,Y0".into(), true));
        assert_eq!(edit(first, contact(Placement::Parallel)), ("X0,X5,Y0".into(), false));
        let end = Target::Action(0);
        assert_eq!(edit(end, contact(Placement::After)), ("X0,X5,Y0".into(), true));
        let coil = |place| ElementEdit::InsertAction("OUT Y5".into(), place);
        assert_eq!(edit(end, coil(Placement::Before)).0, "X0,Y5,Y0");
        assert_eq!(edit(end, coil(Placement::After)).0, "X0,Y0,Y5");
    }
}
