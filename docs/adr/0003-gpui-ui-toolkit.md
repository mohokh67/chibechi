# gpui and gpui-component for the UI

ChiBeChi's UI uses gpui (the Metal-rendered framework behind the Zed editor) with gpui-component, even though both are pre-1.0 and installed from git. Clear charts and visuals are the top UX priority, and gpui-component gives line, bar, area and pie charts, a virtualized data table and tree views out of the box, already proven in a real-time trading app (Longbridge Pro), while keeping the whole app in Rust.

## Considered Options

- **egui**: mature and simple, but plain-looking and hard to polish.
- **Tauri**: best chart libraries, but the UI would be TypeScript in a web view, not Rust, with extra memory use.
- **iced**: good theming, but every chart is drawn by hand.

## Consequences

- Pin gpui and gpui-component to exact git revisions, and expect API breaks on each upgrade.
- v1 ships without VoiceOver support, because gpui has little or none. Keyboard navigation and a color-blind-safe palette are still required. Add VoiceOver when gpui supports it.
