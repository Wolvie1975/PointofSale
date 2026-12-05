<!-- CO1-Find: client looks up today's active visit by phone or email. -->
<script lang="ts">
  import { api } from '$lib/api';
  import { flow } from '$lib/flow.svelte';
  import TopBar from '$lib/components/TopBar.svelte';
  import StepFooter from '$lib/components/StepFooter.svelte';

  let contact = $state('');
  let searching = $state(false);
  let error = $state('');

  const trimmed = $derived(contact.trim());
  const ready = $derived(trimmed.replace(/\D/g, '').length >= 7 || trimmed.includes('@'));

  async function lookup() {
    if (searching || !ready) return;
    searching = true;
    error = '';
    try {
      const visit = await api.findCheckoutVisit(trimmed);
      if (!visit) {
        error = 'No active visit found for today with that phone number or email.';
      } else {
        flow.checkoutVisit = visit;
        flow.screen = 'checkoutVisit';
      }
    } catch (e) {
      error = String(e);
    } finally {
      searching = false;
    }
  }
</script>

<TopBar label="Check out" />
<main>
  <h1 style="font-size:2.4rem">Find your visit</h1>
  <p class="muted" style="margin-top:0.4rem">Enter the phone number or email you booked with.</p>

  <div class="field">
    <label for="co-contact">Phone or email</label>
    <input
      id="co-contact"
      type="text"
      autocomplete="off"
      spellcheck="false"
      placeholder="Phone number or email"
      bind:value={contact}
    />
  </div>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
</main>
<StepFooter
  nextLabel={searching ? 'Looking up…' : 'Find my visit'}
  disabled={!ready || searching}
  hint={ready ? '' : 'Enter your phone number or email'}
  onNext={lookup}
/>

<style>
  .field {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    margin-top: 1.4rem;
    max-width: 38rem;
  }
  label { font-weight: 700; }
  .error {
    margin-top: 1.2rem;
    padding: 0.9rem 1.2rem;
    border: 1px solid var(--accent);
    border-radius: 0.9rem;
    max-width: 38rem;
  }
</style>
