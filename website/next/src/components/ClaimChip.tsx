import { CLAIMS, claim, claimChipLabel, type Surface } from '@site/claims.ts';
import { checkClaims, checkUse } from '@site/claims-check.ts';
import { claimsContext } from '@site/claims-context.ts';
import styles from './ClaimChip.module.css';

/**
 * The only way a status chip reaches a page (a test fails if anything else imports `claimChipLabel`). Rendering
 * it runs the registry rules for this claim on this surface, so a chip without an entry, or one that breaks a
 * rule, stops the build. Server Component. The chip is plain text on purpose: the cited docs page is linked
 * from the surrounding copy, and a second small link target would fail the 44 px target rule on phones.
 */
export function ClaimChip({ id, surface }: { id: string; surface: Surface }) {
  const c = claim(id);
  const errors = [...checkClaims([c], claimsContext()), ...checkUse(CLAIMS, [{ id, surface }])];
  if (errors.length) throw new Error(`Claims registry violations:\n- ${errors.join('\n- ')}`);
  return (
    <span className={styles.chip} data-claim={id} data-status={c.status}>
      {claimChipLabel(c)}
    </span>
  );
}
