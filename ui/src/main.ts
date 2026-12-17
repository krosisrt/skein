import '@xterm/xterm/css/xterm.css';
import '@krosis/theme-kit/interface.css';
import '@krosis/theme-kit/controls.css';
import './app.css';
import App from './App.svelte';
import { mount } from 'svelte';
import { platform } from '$lib/platform';
import { plainInputs } from '$lib/plainInput';
import { paintInterface } from '$lib/interface.svelte';

plainInputs();

// The top bar differs per platform (DESIGN §2a): set it before the first paint.
document.documentElement.dataset.platform = platform(navigator.userAgent);
// The interface as last seen, before hosts.toml is read (no light flash in a dark app).
paintInterface();

const app = mount(App, { target: document.getElementById('app')! });

export default app;
