import '@krosis/theme-kit/interface.css';
import '@krosis/theme-kit/controls.css';
import '../app.css';
import { mount } from 'svelte';
import { platform } from '$lib/platform';
import { plainInputs } from '$lib/plainInput';
import { paintInterface } from '$lib/interface.svelte';
import SettingsApp from './SettingsApp.svelte';

// The settings window (owner, 2026-11-20: a separate window, as Kairo's). Same pre-paint setup as
// the main window: platform, and the interface as last seen (SettingsApp then keeps it current).
document.documentElement.dataset.platform = platform(navigator.userAgent);
paintInterface();
plainInputs();

mount(SettingsApp, { target: document.getElementById('settings-root')! });
