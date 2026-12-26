//! The stylesheet: every `mac-*` class, coloured by `@mac_*` ([`Palette::css_colors`]).

use super::Palette;

pub fn stylesheet(p: &Palette) -> String {
    let mut s = p.css_colors();
    s.push_str(SHEET);
    // The check on a switch that is on, in the colour of its track.
    let check = if p.dark { CHECK_DARK } else { CHECK_LIGHT };
    s.push_str(&format!("switch.mac-switch:checked > slider {{ background-image: url(\"{check}\"); }}\n"));
    s
}

const CHECK_DARK: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAYAAABXAvmHAAAE70lEQVR42u1Yz2tcVRQ+5973c35lxii4dS0uxElp2oZmEBoXLs20NLXdmAhdCf4Bk+DGhaAgCDZuqqbWidVNQWKVGWlrCknsohREKq7FppM0836/c4+LZCSmM+OkmTYtvG/5Hu++73vnO+d79wIkSJAgQYIECfoHZsZajbUas1apsHjqyO+89n8itCeJPCLyZ9c4W7DpLUTINf1o7vQhvNO61+45fFLI1+sg/9Dv2gNG4cdsXh5QBOB5tBr5dOz4sHETABAR1c5nnwiPrayAViphnILs+5kBeeDe3TBYXwt9y5KDDPAeIvL8fPuPve8WqtVYKxYxurAYTNqWfna9EcUC0WTgmGJQAJADABgfh7YWEvtNvlTC+Mtr3mQ6bZwLg1ixYsnMLIVAQBAC4GMAgE4VwH30vUREOl93hzNZ4zrFzESEiAIBIbYsXXOb4dTJI+YsM4t2/t+3ClSrm+S/uB4OZXPGZVbARAoQBTJwnC/omueEH508Ys7Waqx1Ir8vFahWWZbLSJ//7L2QTusrgLIQBqFCgUIpjrM5Q3Oa0eyJg8bUpsWAANqP0MdegUqFRbmMNHeVC6mUXpWaLARBQEIIwcRR/hlDc5vRpRMHjalqleXoaHfyPQvoR7xXKiympwHmrq4VDCteMG1ZdN2QpJCSlKLMgKE7G/FSHLmTzCxu3wbuFF67GqPbUjDeTmZmprMv260xPw+IiPT1jXA2ndWG1lfDSEqhkyJKpUwZeLQc+trYxEi+8fsu1sddx/t6NHe6ZN/pNhl2rIK1GshSCeOLN8Jz6Yw+uXE/jIVAjRUrwzQEMDUcJ3rl9FH7z1aP9PpxsBv56WnAF8fW8yAz3+cKm/Ee+GrV8eLSqUPmrSqzLGP3ly0vs14sYvTV9eDDwrPGO417YYyAGjMrXZcgJKw5nnrtzcPG0m7JdxXQCpmLi+G7hUH9g9W7QYCAkEobZhjFt0LPOToxkm90q0RrjQuLwWTKNs75fhQDg8asWErJUkNsboSHz4ymFlu5sNveEj34N08EAAwohDCdZkCmob1kWJmFuatrBURUzA829s6UDfzo35QVQrBpa8LzorfPjKYWt2Y9Pcxw6CigXgfFzKiY51yHGumMaRARSSllsxnGli2HOolgZlkqYXy+7g7btv5p4MVKKYWIiCiQTEsXjhNOnTpiz7aEPuxo7ihgZgbV9DTgxGHrN6dJrxKpm5mcKZVSsRRC27jfXkTPKTtszi4vs74X8j0lcauxPrm8Vnju+cyCZcmhjfthLIXQSKk4mzM036Olv/9qjp19Pd8AAOhXyvZFAABAa9pshlBmwbIfFBH4tOSuyhIAQHqQ6lKTRdcNSAopFaloYNDQN9aiS8cPGm9UqyzHx0H1ElR7bmIAgDIiMbOYGMk3Qr855nu0lM0ZGm3ZqbllJz0bXtGz4ZV+pWzfKrCtOQUiqnaVUKSUlTIEAIDvhkpIIVopG0e0HPjy2MQINnab4n0V0F0EakqxAgBAgaIfKds3C/1H8da0edBOvLkbwU3yui4Bke65gRp7VOT3tB/YXgnTyvyg6bLoOUEEAlGTEoUEsdeUfSQV2F6JapXlxEi+4bpRmYga2YKpp1KGZtlS9iNlH9sOCwDgQj14+dtf6btvVuini78E463x+/QeCfJTdq5Z2fqNaP1OJMfUCRIkSJAgQQ/4B47laSgRaQDXAAAAAElFTkSuQmCC";
const CHECK_LIGHT: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAYAAABXAvmHAAAEj0lEQVR42u2YzU9cVRjGn/ecc5kPYIYB/QO6bWIsMlCNaabEpJho3NQpyexMZExc1b/gMunGnU1cCWuqzLVx00SxGkowqRYqGhN00cS9yiDzPdxzzuviDm2wAwIzFDDzbG9y7/Oe85z3d98DdNVVV1111dUZFp0+S0xI3ZO4fBkALHJkz9B68tML6rrijOwAE0A89NZ3/fW+wXcJiAm/Nlf0Rh7tPDvFBQSxGYo7kXo0/g2FEmNgA+tXN2AqV6r5kTW4oFZxEqfCf/ahwtK4rkV6P6TQwBjX/mhwvVAXTmSISN4AiLHeerHViZtPLSrMJP1oem2KVPR9rhc0SIQAaFjfMhADAJwHn74CUqywRDqaXp2iUP8M/IoFrATAIEmAEET4GAD22oGTi1CaJZZI96d/eIWc6CfwqxYwBBABwkCGpW0Us5XPhvNwWcAjc3oOcZolPDKRaw9GSfV/RdYMwPoAkQBYU/g5Zet/3qzOv/TBzi6dnjbaNB9Pf3/Od2IPCZSArlmQFGCrKRRXvF2crcxfyDbNG6B1/k8gQq6ARyaeWU5o1Z8XpBIwNdM071NkSPF26XZl/kI2iBj2NX+IApiQWlRwWcFlcWTz7jTimeWE5sQCqXCSddkAUgLGUCjm8HZxRcniVJD5ad4LXoeMUAsKuq5ALmcPBao0BDwyvZM/f07hxFWubfgg4QDGkOqTbP1VRYUrW7cubQKuAA72fjos3n2/NtfwRh7BZXHAHy1CKug4vZM/zVBPbIobWxokFNhYqIhg8KbjF0e2vJd/3zkjHfgbZYI7TbH1iQEj+76k0GCAd13bIL88XvGSvxzoY9lVBzNJPzr540ci/Px1rv+lAVJgthAOWMi/WZder+XHVg5rfv8zkIJELmeNjL5D4cEdvDeEkEMsw3PxzHICHpl9z8QuyvZd53ohMA/LIAkIQdIvvnlU8wc7xIwBsAGICSRCvF0yQoVf0Dy4EM8sJ5Aj27KIFCssjT+hrK41KcsMSIYTFexX3yt5F+8jxeoo5vcvYGnaAkwk9JxtlDdJxXrAxoCk5O2SJhUe3bOI/6KsighulLJVLzmL1OK+oGpjB3IW7jSVP03+Br/yGrNZo56YBFsNEoobxdZFpPOPKWuc2B1Yy2ADQFBA2UHFunyz6g3PIrvqYGlc41hHynRewrtm4m/cSejYuQVS4VFuFJtdxGoKxRTr+oqiwkTQAoFOUbZzM/EO/jPLCc2DexTRWOmT2+MAULbOPSLnCagCyjpc37xdmX/x7eB9sAcBVfuHGMBOt9m6dWlTUWGCdX2FQjG1O06R0bLPd8s+3yUZSbKutE3Zzt9KNOHVeieMhYoGC6KrQWzapOzxXKvsW4QNjJEQnaBs5yK0qzkF3eapOMEYEAkQCbC1ED1goMC6PHFc5tubB3bvxNcknCT7FR8EAimCkEL4pVdL3sX7x2W+/YHmX8OJkJFEMFlJ2MZmE1TcFqiewYSVlwAQvfpguDfz6xfRzPq3fZNr6ccFnt0rQX4m016HrlWI4bLAOgjnwVj3CLnjyXxXXXXVVVdd/a/0DxWwyWnuyqcOAAAAAElFTkSuQmCC";

const SHEET: &str = r#"
/* ---- Window ---- */
window.mac-window, window.mac-window.background, dialog.mac-dialog {
  font-family: "Inter Variable", "Inter", sans-serif;
  font-size: 13.5px;
  color: @mac_ink;
}
window.mac-window { background: none; background-color: @mac_bg; }
.mac-shell { background-color: @mac_bg; }
.mac-title { font-size: 22px; font-weight: 650; letter-spacing: -0.4px; }
.mac-brand { font-size: 18px; font-weight: 700; letter-spacing: -0.3px; }
.mac-dialog-title { font-size: 18px; font-weight: 650; letter-spacing: -0.2px; }
.mac-h2 { font-size: 14px; font-weight: 650; }
.mac-strong { font-size: 13.5px; font-weight: 600; }
.mac-text { font-size: 13.5px; }
.mac-row-title { font-size: 13.5px; font-weight: 500; }
.mac-widget-label { font-size: 13px; font-weight: 600; }
.mac-cap { font-size: 12.5px; }
.mac-mut { color: @mac_mut; }
.mac-small { font-size: 12.5px; color: @mac_mut; }
.mac-tiny { font-size: 12px; color: @mac_mut; }
.mac-num { font-size: 28px; font-weight: 600; letter-spacing: -0.8px; }
.mac-num-m { font-size: 24px; font-weight: 600; letter-spacing: -0.6px; }
.mac-name { font-size: 20px; font-weight: 650; letter-spacing: -0.3px; }
.mac-tnum { font-feature-settings: "tnum"; }
.mac-mono { font-family: "Google Sans Code", monospace; font-size: 12.5px; }
.mac-dot { min-width: 8px; min-height: 8px; border-radius: 99px; background-color: @mac_mut; }
.mac-dot.live { background-color: @mac_green; }
.mac-dot.busy { background-color: @mac_orange; }
.mac-dot.bad { background-color: @mac_red; }

/* ---- Icon colours: one, but for states ---- */
.mac-t-mut { color: @mac_mut; }
.mac-t-link, .mac-t-home, .mac-t-phone, .mac-t-camera, .mac-t-desktop, .mac-t-files, .mac-t-photos, .mac-t-apps { color: @mac_link; }
.mac-t-red { color: @mac_red; }
.mac-t-green { color: @mac_green; }
.mac-t-orange { color: @mac_orange; }
.mac-t-white { color: white; }

/* ---- Sidebar ---- */
.mac-side { background-color: @mac_side; padding: 0 12px 14px 12px; }
.mac-side.over { box-shadow: 0 10px 40px rgba(0,0,0,.35); }
.mac-side-head { font-size: 12.5px; font-weight: 600; color: @mac_mut; padding: 14px 16px 6px 16px; }
button.mac-nav {
  min-height: 44px;
  padding: 0 16px;
  border: none;
  border-radius: 99px;
  background: none;
  box-shadow: none;
  color: @mac_ink;
  font-size: 14px;
  font-weight: 500;
}
button.mac-nav label, button.mac-search-btn label { padding-top: 1px; }
button.mac-nav:hover { background-color: @mac_hover; }
button.mac-nav mac-icon { color: inherit; }
button.mac-nav.on, button.mac-nav.on label { color: @mac_on_sel; }
button.mac-nav.on { background-color: @mac_sel; font-weight: 650; }
button.mac-search-btn {
  min-height: 44px;
  padding: 0 16px;
  margin-bottom: 10px;
  border: none;
  border-radius: 99px;
  background: none;
  background-color: @mac_ctl;
  box-shadow: none;
  color: @mac_mut;
  font-size: 14px;
  font-weight: 400;
}
button.mac-search-btn:hover { background-image: linear-gradient(@mac_hover, @mac_hover); }
button.mac-ib.mac-fold { opacity: 0; color: @mac_mut; min-width: 28px; min-height: 28px; border-radius: 7px; }
.mac-side:hover button.mac-fold, button.mac-fold:focus-visible { opacity: 1; }
overlay-split-view.mac-split > widget, overlay-split-view.mac-split > .sidebar-pane, overlay-split-view.mac-split > .content-pane { background: none; box-shadow: none; border: none; }
.mac-hair { min-height: 1px; background-color: @mac_line; }
button.mac-nav:focus-visible, button.mac-search-btn:focus-visible,
button.mac-btn:focus-visible, button.mac-ib:focus-visible, button.mac-link:focus-visible, .mac-ib > button:focus-visible {
  outline: 2px solid @mac_blue; outline-offset: 1px;
}

/* ---- Window buttons: the desktop's own set, plain ---- */
.mac-controls > button {
  min-width: 34px; min-height: 34px; padding: 0; margin: 0;
  border: none; border-radius: 99px; background: none; box-shadow: none; color: @mac_ink;
}
.mac-controls > button:hover { background-color: @mac_hover; }
.mac-controls > button:active { background-color: @mac_press; }
.mac-controls > button:backdrop { color: alpha(@mac_mut, 0.7); }

/* ---- Toolbar ---- */
.mac-toolbar { min-height: 60px; padding: 0 14px 0 24px; }
.mac-toolbar.narrow { padding-left: 18px; }
.mac-group {
  min-height: 36px;
  border-radius: 99px;
  background-color: @mac_glass;
  box-shadow: none;
}
.mac-glass {
  background-color: @mac_glass;
  border-radius: 28px;
}
button.mac-ib, menubutton.mac-ib > button {
  min-width: 36px; min-height: 36px;
  padding: 0; margin: 0; border: none; border-radius: 99px;
  background: none; box-shadow: none; color: @mac_ink;
}
button.mac-ib.wide { min-width: 42px; }
button.mac-ib.small { min-width: 32px; min-height: 32px; }
button.mac-ib:hover, menubutton.mac-ib > button:hover { background-color: @mac_hover; }
button.mac-ib:active, button.mac-ib:checked, button.mac-ib.on, menubutton.mac-ib > button:checked { background-color: @mac_sel; color: @mac_on_sel; }
button.mac-ib:disabled { color: alpha(@mac_ink, 0.35); }
button.mac-ib.rec { color: @mac_red; }

/* ---- Buttons ---- */
button.mac-btn {
  min-height: 40px;
  padding: 0 18px;
  border: none;
  border-radius: 99px;
  background: none;
  background-color: @mac_ctl;
  box-shadow: none;
  color: @mac_ink;
  font-size: 13.5px;
  font-weight: 600;
}
button.mac-btn:hover { background-image: linear-gradient(@mac_hover, @mac_hover); }
button.mac-btn:active { background-image: linear-gradient(@mac_press, @mac_press); }
button.mac-btn.primary { background-color: @mac_blue; color: @mac_on_blue; }
button.mac-btn.destructive { color: @mac_red; }
button.mac-btn.destructive.primary { background-color: @mac_red; color: @mac_bg; }
button.mac-btn:disabled { opacity: 0.45; }
button.mac-link {
  min-height: 0; padding: 0; border: none; background: none; box-shadow: none; border-radius: 5px;
  color: @mac_link; font-size: 13px; font-weight: 400;
}
button.mac-link:hover { text-decoration: underline; }

/* ---- Cards and lists ---- */
.mac-card { background-color: @mac_card; border-radius: 24px; }
.mac-p-0 { padding: 0; } .mac-p-12 { padding: 12px; } .mac-p-14 { padding: 14px; } .mac-p-16 { padding: 16px; } .mac-p-18 { padding: 18px; }
button.mac-card { border: none; box-shadow: none; padding: 0; font-weight: 400; color: @mac_ink; }
button.mac-card:hover { background-image: linear-gradient(@mac_hover, @mac_hover); }
list.mac-list, listview.mac-list { background: none; background-color: @mac_card; border-radius: 24px; color: @mac_ink; }
list.mac-list > row, listview.mac-list > row {
  min-height: 51px;
  padding: 0;
  border-radius: 0;
  background: none;
  border-top: 1px solid @mac_line;
  color: @mac_ink;
  outline-offset: -3px;
}
list.mac-list > row > box, listview.mac-list > row > box { padding: 7px 14px; }
list.mac-list > row:first-child, listview.mac-list > row:first-child { border-top: none; min-height: 52px; border-top-left-radius: 24px; border-top-right-radius: 24px; }
list.mac-list > row:last-child, listview.mac-list > row:last-child { border-bottom-left-radius: 24px; border-bottom-right-radius: 24px; }
list.mac-list > row.go:hover, listview.mac-list > row:hover { background-color: @mac_hover; }
list.mac-list > row.go:active { background-color: @mac_sel; }
list.mac-list > row:selected, listview.mac-list > row:selected, gridview.mac-grid > child:selected { background-color: @mac_sel; color: @mac_on_sel; }
list.mac-list > row:focus-visible, listview.mac-list > row:focus-visible { outline: 2px solid @mac_blue; }
list.mac-list > row:disabled { opacity: 0.5; }
gridview.mac-grid { background: none; color: @mac_ink; }
gridview.mac-grid > child { border-radius: 16px; padding: 6px; background: none; outline-offset: -2px; }
gridview.mac-grid > child:hover { background-color: @mac_hover; }
gridview.mac-grid > child:focus-visible { outline: 2px solid @mac_blue; }

/* ---- Controls ---- */
.mac-seg { padding: 2px; border-radius: 99px; background-color: @mac_ctl; }
.mac-seg > button {
  min-height: 30px; min-width: 0; padding: 0 16px; margin: 0;
  border: none; border-radius: 99px; background: none; box-shadow: none;
  color: @mac_ink; font-size: 13px; font-weight: 600;
}
.mac-seg > button:hover:not(:checked) { background-color: @mac_hover; }
.mac-seg > button:checked, .mac-seg > button:checked label { color: @mac_on_blue; }
.mac-seg > button:checked { background-color: @mac_blue; }
.mac-seg > button:focus-visible { outline: 2px solid @mac_blue; outline-offset: 0; }
switch.mac-switch { min-width: 44px; min-height: 28px; padding: 0 3px; border: none; border-radius: 99px; background: none; background-color: @mac_ctl; box-shadow: inset 0 0 0 2px @mac_mut; transition: background-color 150ms ease-out; }
switch.mac-switch:checked { background-color: @mac_blue; box-shadow: none; }
switch.mac-switch > slider { min-width: 14px; min-height: 14px; margin: 7px 4px; border: none; border-radius: 99px; background: none; background-color: @mac_mut; box-shadow: none; }
switch.mac-switch:checked > slider { min-width: 20px; min-height: 20px; margin: 4px 1px; background-color: @mac_on_blue; background-size: 14px 14px; background-position: center; background-repeat: no-repeat; }
switch.mac-switch > image { opacity: 0; }
switch.mac-switch:focus-visible { outline: 2px solid @mac_blue; outline-offset: 1px; }
switch.mac-switch:disabled { opacity: 0.45; }
scale.mac-slider { padding: 14px 0; min-height: 0; }
scale.mac-slider > trough { min-height: 12px; border: none; border-radius: 99px; background: none; background-color: @mac_ctl; box-shadow: none; }
scale.mac-slider > trough > highlight { min-height: 12px; border: none; border-radius: 99px; background: none; background-color: @mac_fill; }
scale.mac-slider > trough > slider { min-width: 5px; min-height: 28px; margin: -8px 0; border: none; border-radius: 99px; background: none; background-color: @mac_blue; box-shadow: 0 0 0 4px @mac_card; }
scale.mac-slider:focus-visible > trough > slider { outline: 2px solid @mac_blue; }
entry.mac-field, text.mac-field, .mac-field > text, entry.mac-search {
  color: @mac_ink; font-size: 13.5px;
}
entry.mac-field, entry.mac-search {
  min-height: 40px; padding: 0 16px; border: none; border-radius: 16px;
  background: none; background-color: @mac_ctl; box-shadow: none; outline: none;
}
entry.mac-search { min-height: 40px; font-size: 13px; padding: 0 14px; border-radius: 99px; }
entry.mac-search > image { color: @mac_mut; }
entry.mac-field > text > placeholder, entry.mac-search > text > placeholder { color: @mac_mut; opacity: 1; }
entry.mac-field:focus-within, entry.mac-search:focus-within { box-shadow: 0 0 0 3px alpha(@mac_blue, 0.65); }
entry.mac-field.error { box-shadow: 0 0 0 2px @mac_red; }
spinner.mac-spin { color: @mac_mut; }
progressbar.mac-progress > trough { min-height: 12px; border: none; border-radius: 99px; background: none; background-color: @mac_ctl; }
progressbar.mac-progress > trough > progress { min-height: 12px; border: none; border-radius: 99px; background: none; background-color: @mac_fill; }

/* ---- Quick Settings tiles: a rounded card, a pill in the primary colour when on ---- */
button.mac-qs {
  min-height: 76px; padding: 0 20px; border: none; border-radius: 24px;
  background: none; background-color: @mac_card; box-shadow: none; color: @mac_ink; font-weight: 400;
  transition: border-radius 200ms ease-out, background-color 150ms ease-out;
}
button.mac-qs.compact { min-height: 64px; padding: 0 16px; background-color: @mac_ctl; }
button.mac-qs:hover { background-image: linear-gradient(@mac_hover, @mac_hover); }
button.mac-qs:active { background-image: linear-gradient(@mac_press, @mac_press); }
button.mac-qs.on { border-radius: 38px; background-color: @mac_blue; color: @mac_on_blue; }
button.mac-qs.compact.on { border-radius: 32px; }
button.mac-qs:disabled { color: alpha(@mac_ink, 0.45); }
button.mac-qs:focus-visible { outline: 2px solid @mac_blue; outline-offset: 2px; }
.mac-qs-label { font-size: 14.5px; font-weight: 650; }
.mac-qs-state { font-size: 12.5px; }

/* ---- Picture choice ---- */
button.mac-choice { padding: 0; border: none; background: none; box-shadow: none; border-radius: 20px; color: @mac_ink; font-weight: 400; }
button.mac-choice .mac-art { border-radius: 20px; background-color: @mac_ctl; }
button.mac-choice.on .mac-art { box-shadow: 0 0 0 3px @mac_blue; }
button.mac-choice:focus-visible { outline: 2px solid @mac_blue; outline-offset: 6px; }
.mac-radio { min-width: 18px; min-height: 18px; border-radius: 99px; box-shadow: inset 0 0 0 1.5px @mac_mut; color: transparent; }
button.mac-choice.on .mac-radio { background-color: @mac_blue; box-shadow: none; color: @mac_on_blue; }

/* ---- Pictures ---- */
.mac-thumb { border-radius: 16px; background-color: @mac_ctl; }
.mac-thumb-play { min-width: 34px; min-height: 34px; border-radius: 99px; background-color: rgba(0,0,0,.55); color: white; }
.mac-app-label { font-size: 11.5px; font-weight: 500; }
.mac-tile { color: white; }
.mac-badge, button.mac-nav.on label.mac-badge { padding: 1px 8px; border-radius: 10px; background-color: @mac_blue; color: @mac_on_blue; font-size: 12px; font-weight: 700; }

/* ---- Drop zone, notices, empty ---- */
button.mac-drop { padding: 0 12px; border: 1.5px dashed @mac_track; border-radius: 24px; background: none; box-shadow: none; color: @mac_mut; font-size: 13.5px; font-weight: 400; }
button.mac-drop:hover { background-color: alpha(@mac_ink, 0.03); }
button.mac-drop:focus-visible { outline: 2px solid @mac_blue; outline-offset: 1px; }
button.mac-drop.over { border-color: @mac_link; background-color: alpha(@mac_blue, 0.12); color: @mac_ink; }
.mac-notice { padding: 10px 12px 10px 18px; border-radius: 24px; background-color: @mac_card; }
.mac-notice.wait { background-color: alpha(@mac_orange, 0.16); }
.mac-notice.bad { background-color: alpha(@mac_red, 0.16); }

/* ---- Popovers, menus, dialogs ---- */
popover.mac-pop > contents {
  padding: 14px; border: none; border-radius: 24px;
  background: none; background-color: @mac_raised; color: @mac_ink;
  box-shadow: 0 8px 28px @mac_shadow;
}
popover.mac-pop > arrow { background: none; background-color: @mac_raised; border: none; }
popover.mac-pop.menu > contents { padding: 8px; border-radius: 20px; }
button.mac-item { min-height: 40px; padding: 0 14px; border: none; border-radius: 14px; background: none; box-shadow: none; color: @mac_ink; font-size: 13.5px; font-weight: 500; }
button.mac-item:hover, button.mac-item:focus-visible { background-color: @mac_hover; outline: none; }
button.mac-item.destructive { color: @mac_red; }
button.mac-item:disabled { color: alpha(@mac_ink, 0.4); }
.mac-sep { min-height: 1px; margin: 5px 10px; background-color: @mac_line; }
dialog.mac-dialog sheet, dialog.mac-dialog floating-sheet > sheet { background-color: @mac_raised; border-radius: 28px; }
tooltip.background { font-size: 12px; border-radius: 10px; }

/* ---- Phone pane ---- */
.mac-pane { background-color: @mac_side; }
.mac-pane.only { background-color: @mac_bg; border: none; }
.mac-pane .cm-pane { background: none; }
scrolledwindow.mac-scroll undershoot, scrolledwindow.mac-scroll overshoot { background: none; box-shadow: none; }
.mac-under { background-color: @mac_line; min-height: 1px; }
"#;

#[cfg(test)]
mod tests {
    use super::super::tokens::{DARK, LIGHT};
    use super::*;

    #[test]
    fn every_colour_used_is_defined_and_the_braces_match() {
        for p in [DARK, LIGHT] {
            let css = stylesheet(&p);
            assert_eq!(css.matches('{').count(), css.matches('}').count());
            for part in css.split("@mac_").skip(1) {
                let name: String = part.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                assert!(css.contains(&format!("@define-color mac_{name} ")), "{name}");
            }
        }
    }
}
