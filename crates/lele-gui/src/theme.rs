pub const DARK_CSS: &str = r#"
window.background, window, .background {
    background-color: #16171a;
    background-image: none;
    color: #e6e8ec;
    font-family: "Inter", "SF Pro Text", "Cantarell", sans-serif;
}
.header-bar {
    background-color: #1c1e22;
    border-bottom: 1px solid #2b2e35;
    padding: 8px 14px;
}
.sidebar {
    background-color: #1a1c20;
    border-right: 1px solid #2b2e35;
    padding: 10px 8px;
}
.nav-btn {
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: 8px;
    padding: 8px 12px;
    color: #b4b9c4;
    font-weight: 500;
    box-shadow: none;
}
.nav-btn:hover {
    background-color: #25282e;
    color: #ffffff;
}
.nav-btn.active {
    background-color: #2b303a;
    color: #ffffff;
    font-weight: 600;
}
.card {
    background-color: #1f2126;
    border: 1px solid #2d3038;
    border-radius: 12px;
    padding: 16px;
}
.card-title {
    font-size: 12px;
    font-weight: 600;
    color: #8f96a3;
    letter-spacing: 0.4px;
}
.big-metric {
    font-size: 24px;
    font-weight: 700;
    font-family: "JetBrains Mono", "SF Mono", monospace;
    color: #f3f5f8;
}
.mono-val {
    font-family: "JetBrains Mono", "SF Mono", monospace;
    font-weight: 600;
}
.muted {
    color: #8f96a3;
    font-size: 12px;
}
.pill-normal {
    background-color: rgba(48, 209, 88, 0.16);
    color: #30d158;
    border: 1px solid rgba(48, 209, 88, 0.35);
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 11px;
    font-weight: 700;
}
.pill-elevated {
    background-color: rgba(255, 159, 10, 0.16);
    color: #ff9f0a;
    border: 1px solid rgba(255, 159, 10, 0.35);
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 11px;
    font-weight: 700;
}
.pill-critical {
    background-color: rgba(255, 69, 58, 0.18);
    color: #ff453a;
    border: 1px solid rgba(255, 69, 58, 0.4);
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 11px;
    font-weight: 700;
}
.primary-clean-btn {
    background-color: #0a84ff;
    background-image: none;
    color: #ffffff;
    border-radius: 10px;
    padding: 12px 20px;
    font-weight: 700;
    font-size: 13px;
    border: none;
    box-shadow: none;
}
.primary-clean-btn:hover {
    background-color: #2693ff;
    background-image: none;
}
.primary-clean-btn:disabled {
    background-color: #1c3a5e;
    background-image: none;
    color: #7ea8d8;
}
.danger-btn {
    background-color: rgba(255, 69, 58, 0.18);
    background-image: none;
    color: #ff6961;
    border: 1px solid rgba(255, 69, 58, 0.4);
    border-radius: 8px;
    padding: 8px 14px;
    font-weight: 600;
    box-shadow: none;
}
.danger-btn:hover {
    background-color: rgba(255, 69, 58, 0.28);
    background-image: none;
}
button {
    background-color: #2b2e36;
    background-image: none;
    color: #e6e8ec;
    border: 1px solid #3a3e48;
    border-radius: 8px;
    box-shadow: none;
}
button:hover {
    background-color: #353943;
    background-image: none;
    color: #ffffff;
}
button:active {
    background-color: #3f4450;
    background-image: none;
}
button:disabled {
    background-color: #22252b;
    background-image: none;
    color: #6b7280;
    border-color: #2d3038;
}
entry, searchbar, searchentry, spinbutton {
    background-color: #16181d;
    background-image: none;
    color: #e6e8ec;
    border: 1px solid #343842;
    border-radius: 8px;
    caret-color: #e6e8ec;
}
list, listbox, listbox row {
    background-color: transparent;
    color: #e6e8ec;
}
listbox row:hover {
    background-color: #252830;
}
popover contents {
    background-color: #1f2126;
    color: #e6e8ec;
    border: 1px solid #343842;
}
switch {
    background-color: #343842;
    border-radius: 999px;
}
switch:checked {
    background-color: #0a84ff;
}
.result-banner {
    background-color: rgba(48, 209, 88, 0.12);
    border: 1px solid rgba(48, 209, 88, 0.3);
    border-radius: 10px;
    padding: 10px 14px;
}
progressbar trough {
    background-color: #2a2d34;
    border-radius: 6px;
    min-height: 10px;
}
progressbar progress {
    background-color: #0a84ff;
    border-radius: 6px;
    min-height: 10px;
}
textview, textview text {
    background-color: #16181d;
    color: #e6e8ec;
    caret-color: #e6e8ec;
}
notebook, notebook stack {
    background-color: #1f2126;
    color: #e6e8ec;
}
notebook > header {
    background-color: #1a1c20;
    border-bottom: 1px solid #2d3038;
}
notebook tab {
    color: #9ca3af;
    padding: 6px 12px;
}
notebook tab:checked {
    color: #ffffff;
    border-bottom: 2px solid #0a84ff;
}
paned > separator {
    background-color: #2d3038;
    min-width: 4px;
    min-height: 4px;
}
.grid-hdr {
    background-color: #252830;
    border-bottom: 1px solid #3a3e48;
    padding: 4px 8px;
    font-weight: 700;
}
.status-bar {
    background-color: #1a1c20;
    border-top: 1px solid #2d3038;
    padding: 6px 12px;
}
"#;

pub const LIGHT_CSS: &str = r#"
window.background, window, .background {
    background-color: #f3f4f6;
    background-image: none;
    color: #1c1e21;
    font-family: "Inter", "SF Pro Text", "Cantarell", sans-serif;
}
label {
    color: #1c1e21;
}
.header-bar {
    background-color: #ffffff;
    background-image: none;
    border-bottom: 1px solid #e1e4e8;
    padding: 8px 14px;
}
.sidebar {
    background-color: #eceef1;
    background-image: none;
    border-right: 1px solid #dcdfe4;
    padding: 10px 8px;
}
.nav-btn {
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: 8px;
    padding: 8px 12px;
    color: #4b5563;
    font-weight: 500;
    box-shadow: none;
}
.nav-btn:hover {
    background-color: #e2e5ea;
    background-image: none;
    color: #111827;
}
.nav-btn.active {
    background-color: #ffffff;
    background-image: none;
    color: #111827;
    font-weight: 600;
    border: 1px solid #dcdfe4;
}
.card {
    background-color: #ffffff;
    background-image: none;
    border: 1px solid #dfe2e7;
    border-radius: 12px;
    padding: 16px;
}
.card-title {
    font-size: 12px;
    font-weight: 600;
    color: #6b7280;
    letter-spacing: 0.4px;
}
.big-metric {
    font-size: 24px;
    font-weight: 700;
    font-family: "JetBrains Mono", "SF Mono", monospace;
    color: #111827;
}
.mono-val {
    font-family: "JetBrains Mono", "SF Mono", monospace;
    font-weight: 600;
}
.muted {
    color: #6b7280;
    font-size: 12px;
}
.pill-normal {
    background-color: rgba(40, 167, 69, 0.12);
    color: #1e7e34;
    border: 1px solid rgba(40, 167, 69, 0.35);
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 11px;
    font-weight: 700;
}
.pill-elevated {
    background-color: rgba(255, 149, 0, 0.15);
    color: #b45309;
    border: 1px solid rgba(255, 149, 0, 0.4);
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 11px;
    font-weight: 700;
}
.pill-critical {
    background-color: rgba(220, 38, 38, 0.12);
    color: #b91c1c;
    border: 1px solid rgba(220, 38, 38, 0.35);
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 11px;
    font-weight: 700;
}
.primary-clean-btn {
    background-color: #007aff;
    background-image: none;
    color: #ffffff;
    border-radius: 10px;
    padding: 12px 20px;
    font-weight: 700;
    font-size: 13px;
    border: none;
    box-shadow: none;
}
.primary-clean-btn label {
    color: #ffffff;
}
.primary-clean-btn:hover {
    background-color: #0066d6;
    background-image: none;
}
.primary-clean-btn:disabled {
    background-color: #93c5fd;
    background-image: none;
    color: #ffffff;
}
.danger-btn {
    background-color: rgba(220, 38, 38, 0.1);
    background-image: none;
    color: #b91c1c;
    border: 1px solid rgba(220, 38, 38, 0.35);
    border-radius: 8px;
    padding: 8px 14px;
    font-weight: 600;
    box-shadow: none;
}
.danger-btn label {
    color: #b91c1c;
}
button {
    background-color: #ffffff;
    background-image: none;
    color: #1f2937;
    border: 1px solid #d1d5db;
    border-radius: 8px;
    box-shadow: none;
}
button:hover {
    background-color: #f3f4f6;
    background-image: none;
    color: #111827;
}
button:active {
    background-color: #e5e7eb;
    background-image: none;
}
button:disabled {
    background-color: #f3f4f6;
    background-image: none;
    color: #9ca3af;
    border-color: #e5e7eb;
}
entry, searchbar, searchentry, spinbutton {
    background-color: #ffffff;
    background-image: none;
    color: #111827;
    border: 1px solid #d1d5db;
    border-radius: 8px;
    caret-color: #111827;
}
list, listbox, listbox row {
    background-color: transparent;
    color: #1c1e21;
}
listbox row:hover {
    background-color: #f3f4f6;
}
popover contents {
    background-color: #ffffff;
    color: #1c1e21;
    border: 1px solid #d1d5db;
}
switch {
    background-color: #d1d5db;
    border-radius: 999px;
}
switch:checked {
    background-color: #007aff;
}
.result-banner {
    background-color: rgba(40, 167, 69, 0.1);
    border: 1px solid rgba(40, 167, 69, 0.3);
    border-radius: 10px;
    padding: 10px 14px;
}
progressbar trough {
    background-color: #e5e7eb;
    border-radius: 6px;
    min-height: 10px;
}
progressbar progress {
    background-color: #007aff;
    border-radius: 6px;
    min-height: 10px;
}
textview, textview text {
    background-color: #ffffff;
    color: #111827;
    caret-color: #111827;
}
notebook, notebook stack {
    background-color: #ffffff;
    color: #1c1e21;
}
notebook > header {
    background-color: #f3f4f6;
    border-bottom: 1px solid #d1d5db;
}
notebook tab {
    color: #4b5563;
    padding: 6px 12px;
}
notebook tab:checked {
    color: #111827;
    font-weight: 600;
    border-bottom: 2px solid #007aff;
}
paned > separator {
    background-color: #d1d5db;
    min-width: 4px;
    min-height: 4px;
}
.grid-hdr {
    background-color: #eef0f4;
    border-bottom: 1px solid #d1d5db;
    padding: 4px 8px;
    font-weight: 700;
}
.status-bar {
    background-color: #f3f4f6;
    border-top: 1px solid #d1d5db;
    padding: 6px 12px;
}
"#;
