<script lang="ts">
  /**
   * The update dialog (SKEIN-57, Kairo's OCU-56 dialog): draws `updates.step`
   * (lib/updates.svelte.ts). Mounted once by App, in each terminal window; Skein › Check for
   * Updates… and the title bar's chip open it. theme-kit classes only (.tk-backdrop,
   * .tk-dialog-box, .tk-progress; STYLE.md "Dialogs and popovers"), as Kairo's.
   */
  import { tick } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { fadeMotion } from '@krosis/theme-kit/svelte';
  import { downloadFraction, downloadText, updates } from './updates.svelte';

  let { onclosed }: { /** The dialog went away: the terminal takes the keys back. */ onclosed?: () => void } = $props();

  const step = $derived(updates.step);
  // Out of the way while restarting: Quit's question may then be asked, in the app's own dialog,
  // and this one comes back only if it is cancelled.
  const shown = $derived(step.kind !== 'closed' && step.kind !== 'restarting');

  let box: HTMLElement | undefined = $state();
  // The keys must not reach the terminal under it (a session would get them): the dialog takes
  // the focus at each step, on its default button when it has one; it gives it back when it goes.
  let wasShown = false;
  $effect(() => {
    void step.kind;
    if (shown) {
      wasShown = true;
      void tick().then(() => ((box?.querySelector('.tk-primary') as HTMLElement | null) ?? box)?.focus());
    } else if (wasShown) {
      wasShown = false;
      onclosed?.();
    }
  });

  /** Quit, so that the waiting version installs; with several terminals open, asked first. */
  function quit() {
    updates.close();
    void invoke('quit_app').catch((e) => console.error('quit:', e));
  }

  /** Enter: the default button of the step, if it has one. */
  function primary() {
    if (step.kind === 'available' && !step.info.waits) void updates.install();
    else if (step.kind === 'available') updates.close();
    else if (step.kind === 'latest' || step.kind === 'installed' || step.kind === 'error') updates.close();
  }

  // While it is up it owns the keyboard; the app's own dialogs (.modal-back: a login prompt, Quit's
  // question), when one asks something meanwhile, come first.
  function onKeydown(e: KeyboardEvent) {
    if (!shown || document.querySelector('.modal-back')) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      updates.close();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      e.stopPropagation();
      primary();
    } else if ((e.metaKey || e.ctrlKey) && !['c', 'a'].includes(e.key.toLowerCase())) {
      // ⌘C and ⌘A for the notes; no other shortcut reaches the window underneath.
      e.preventDefault();
      e.stopPropagation();
    }
  }
</script>

<svelte:window onkeydowncapture={onKeydown} />

{#if shown}
  <!-- Only a click on the backdrop itself closes it. -->
  <div
    class="tk-backdrop update-backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) updates.close();
    }}
    in:fadeMotion={{ speed: 'slow' }}
    out:fadeMotion
  >
    <div class="tk-dialog-box" role="dialog" aria-modal="true" aria-labelledby="update-title" tabindex="-1" bind:this={box}>
      {#if step.kind === 'checking'}
        <h2 id="update-title">Checking for updates…</h2>
        <div class="update-progress tk-progress tk-waiting" aria-hidden="true"><div class="tk-progress-fill" style="width: 0%"></div></div>
        <div class="tk-dialog-actions">
          <button class="tk-btn tk-dialog" onclick={() => updates.close()}>Cancel</button>
        </div>
      {:else if step.kind === 'latest'}
        <h2 id="update-title">Skein {step.version} is the latest version.</h2>
        <div class="tk-dialog-actions">
          <button class="tk-btn tk-dialog tk-primary" onclick={() => updates.close()}>OK</button>
        </div>
      {:else if step.kind === 'available' && step.info.waits}
        <!-- Linux: the system installs it, and only while Skein is closed. -->
        <h2 id="update-title">Skein {step.info.version} is ready</h2>
        <p class="update-line">You have {step.info.current}. The new version installs by itself within a few minutes of closing every Skein window.</p>
        <div class="tk-dialog-actions">
          <button class="tk-btn tk-dialog" onclick={quit}>Quit Skein</button>
          <button class="tk-btn tk-dialog tk-primary" onclick={() => updates.close()}>OK</button>
        </div>
      {:else if step.kind === 'available'}
        <h2 id="update-title">Skein {step.info.version} is available</h2>
        <p class="update-line">
          You have {step.info.current}.{#if step.info.date}{' '}Released {step.info.date}.{/if}
        </p>
        {#if step.info.notes.trim()}
          <div class="update-notes">{step.info.notes.trim()}</div>
        {/if}
        <div class="tk-dialog-actions">
          <button class="tk-btn tk-dialog" onclick={() => updates.close()}>Later</button>
          <button class="tk-btn tk-dialog tk-primary" onclick={() => void updates.install()}>Install and Restart</button>
        </div>
      {:else if step.kind === 'downloading'}
        <h2 id="update-title">Updating to Skein {step.info.version}</h2>
        <div
          class="update-progress tk-progress"
          class:tk-waiting={step.total !== null && !step.downloaded}
          class:tk-indeterminate={step.total === null}
          aria-hidden="true"
        >
          <!-- With no size known, the indeterminate bar sizes its own fill. -->
          <div class="tk-progress-fill" style:width={step.total === null ? null : `${downloadFraction(step.downloaded, step.total) * 100}%`}></div>
        </div>
        <p class="update-line">{downloadText(step.downloaded, step.total)}</p>
      {:else if step.kind === 'installing'}
        <h2 id="update-title">Updating to Skein {step.info.version}</h2>
        <div class="update-progress tk-progress tk-waiting" aria-hidden="true"><div class="tk-progress-fill" style="width: 0%"></div></div>
        <p class="update-line">Installing…</p>
      {:else if step.kind === 'installed'}
        <h2 id="update-title">Skein {step.info.version} is installed and starts the next time you open Skein.</h2>
        <div class="tk-dialog-actions">
          <button class="tk-btn tk-dialog tk-primary" onclick={() => updates.close()}>OK</button>
        </div>
      {:else if step.kind === 'error'}
        <h2 id="update-title">{step.title}</h2>
        <p class="update-line update-error">{step.message}</p>
        <div class="tk-dialog-actions">
          <button class="tk-btn tk-dialog tk-primary" onclick={() => updates.close()}>OK</button>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  /* Above every popover and the palette, below the app's own dialogs (App.svelte .modal-back,
     1000): a question asked meanwhile comes first. */
  .update-backdrop {
    z-index: 990;
  }

  .tk-dialog-box:focus {
    outline: none;
  }

  h2 {
    word-break: break-word;
  }

  .update-line {
    margin: 0;
    color: var(--text-secondary);
  }
  .update-error {
    white-space: pre-line;
    word-break: break-word;
  }

  .update-progress {
    margin: 10px 0 8px;
  }

  /* The release notes as written: plain text, its line breaks kept. */
  .update-notes {
    margin-top: 10px;
    max-height: 240px;
    overflow-y: auto;
    padding: 8px 10px;
    background: var(--bg-code);
    border-radius: 6px;
    color: var(--text-primary);
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
    -webkit-user-select: text;
  }
</style>
