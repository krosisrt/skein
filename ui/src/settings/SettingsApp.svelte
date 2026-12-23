<script lang="ts">
  /**
   * The settings window (owner, 2026-11-20: a separate window, as Kairo's; theme-kit §4a):
   * theme-kit's SettingsShell (T12) with skein's sections, About pinned at the bottom. ⌘, (Ctrl+Shift+,), the gear and the palette
   * open it, or bring it forward on a section (`settings-section` event).
   */
  import { type Component, type ComponentProps, onMount, tick } from 'svelte';
  import { fadeMotion } from '@krosis/theme-kit/svelte';
  import { emitTo, listen } from '@tauri-apps/api/event';
  import { SettingsShell } from '@krosis/theme-kit/svelte';
  import { platform } from '$lib/platform';
  import AboutPanel from './AboutPanel.svelte';
  import AppearancePanel from './AppearancePanel.svelte';
  import GeneralPanel from './GeneralPanel.svelte';
  import MacrosPanel from './MacrosPanel.svelte';
  import RuleEditor from '$lib/RuleEditor.svelte';
  import SecretsPanel from '$lib/SecretsPanel.svelte';
  import SshConfigPanel from '$lib/SshConfigPanel.svelte';
  import { setAsker, type Question } from '$lib/dialog';
  import Icon from '$lib/Icon.svelte';
  import { paintInterface, watchInterface } from '$lib/interface.svelte';
  import { savedNote } from '$lib/saved.svelte';


  /** One of skein's icons as the component the shell draws (`size`, `strokeWidth`). */
  type IconProps = { size?: number; strokeWidth?: number };
  type IconName = ComponentProps<typeof Icon>['name'];
  const draw = Icon as unknown as (anchor: unknown, props: Record<string, unknown>) => unknown;
  function icon(name: IconName): Component<IconProps> {
    const named = (anchor: unknown, props: IconProps) =>
      draw(anchor, {
        name,
        get size() {
          return props.size;
        },
        get strokeWidth() {
          return props.strokeWidth;
        },
      });
    return named as unknown as Component<IconProps>;
  }

  // The family's order (owner, 2026-12-13, both apps): General, Appearance, the app's own
  // sections, About last.
  const sections = [
    { id: 'general', label: 'General', icon: icon('general') },
    { id: 'appearance', label: 'Appearance', icon: icon('appearance') },
    { id: 'highlight', label: 'Highlighting', icon: icon('highlight') },
    { id: 'macros', label: 'Macros', icon: icon('macros') },
    { id: 'secrets', label: 'Secrets', icon: icon('secrets') },
    { id: 'connections', label: 'Connections', icon: icon('sshconfig') },
  ];
  const about = { id: 'about', label: 'About', icon: icon('about') };
  const known = (id: string | null): id is string => id === about.id || sections.some((x) => x.id === id);
  const first = new URLSearchParams(location.search).get('section');
  let section = $state(known(first) ? first : 'general');

  // The interface and accent, kept current from hosts.toml (either window may change them).
  $effect(() => paintInterface());
  onMount(() => watchInterface());

  onMount(() => {
    const un = listen<string>('settings-section', (e) => {
      if (known(e.payload)) section = e.payload;
    });
    setAsker(ask);
    return () => void un.then((f) => f());
  });

  /** The current tab's last lines in the main window, for the rule editor's preview. */
  async function recent(): Promise<string[]> {
    return new Promise((resolve) => {
      let done = false;
      const finish = (lines: string[]) => {
        if (done) return;
        done = true;
        resolve(lines);
      };
      void listen<string[]>('settings-recent', (e) => finish(e.payload)).then((un) => {
        void emitTo('main', 'settings-recent-request').catch(() => finish([]));
        setTimeout(() => {
          un();
          finish([]);
        }, 1500);
      });
    });
  }

  // ----- This window's own question dialog (confirmations) -----
  let question = $state<(Question & { value: string; resolve: (v: string | null) => void }) | null>(null);
  let questionFocus: HTMLElement | undefined = $state();
  function ask(q: Question): Promise<string | null> {
    return new Promise((resolve) => {
      question?.resolve(null);
      question = { ...q, value: '', resolve };
      void tick().then(() => questionFocus?.focus());
    });
  }
  function answer(ok: boolean) {
    question?.resolve(ok ? question.value : null);
    question = null;
  }
  /** Linux: no system frame, so the header has the close button (SKEIN-63). */
  const mac = platform(navigator.userAgent) === 'mac';
  async function closeWindow() {
    const { getCurrentWindow } = await import('@tauri-apps/api/window');
    await getCurrentWindow().close();
  }

  function onKey(e: KeyboardEvent) {
    if (question && e.key === 'Escape') {
      e.preventDefault();
      answer(false);
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="win">
  <SettingsShell {sections} pinned={about} bind:selected={section} saved={savedNote.on} label="Settings sections" onclose={mac ? undefined : closeWindow}>
    {#snippet panel(_id)}
    {#if section === 'general'}
      <GeneralPanel />
    {:else if section === 'appearance'}
      <AppearancePanel />
    {:else if section === 'highlight'}
      <RuleEditor {recent} />
    {:else if section === 'macros'}
      <MacrosPanel />
    {:else if section === 'secrets'}
      <SecretsPanel />
    {:else if section === 'connections'}
      <SshConfigPanel />
    {:else if section === 'about'}
      <AboutPanel />
    {/if}
    {/snippet}
  </SettingsShell>

  {#if question}
    <div class="modal-back tk-backdrop" in:fadeMotion={{ speed: 'slow' }} out:fadeMotion>
      <form
        class="modal tk-dialog-box"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="q-title"
        onsubmit={(e) => {
          e.preventDefault();
          answer(true);
        }}
      >
        <h2 id="q-title">{question.title}</h2>
        <p>{question.text}</p>
        <div class="buttons tk-dialog-actions">
          <button type="button" class="tk-btn tk-dialog" onclick={() => answer(false)}>Cancel</button>
          <button type="submit" class="tk-btn tk-dialog tk-primary" bind:this={questionFocus}>{question.ok ?? 'OK'}</button>
        </div>
      </form>
    </div>
  {/if}
</div>

<style>
  /* The shell paints the bar, the list and the page, one surface each (theme-kit §4b). */
  .win {
    height: 100vh;
    overflow: hidden;
    position: relative;
  }
  /* theme-kit draws the dialog (.tk-backdrop, .tk-dialog-box; STYLE.md, Dialogs and popovers). */
  .modal.tk-dialog-box {
    width: min(420px, calc(100% - 32px));
  }
</style>
