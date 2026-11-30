# Implement merger and split cost-basis accounting

## Goal

Extend [Add cost basis to tax calculation](add-cost-basis-to-tax.md) so a sale of
AVGO shares can use actual tax basis carried through the VMware acquisition and
Broadcom's subsequent stock split, rather than a historical VMware price mock.

Scope the rules to individual U.S. federal income-tax treatment. Use Broadcom's
official tax guidance and actual transaction records; a market quote or merger
consideration price does not establish the original VMware tax basis.

## Inputs

Accept source-configured records for one or more VMware tax lots, including:

- Original adjusted basis in USD cents, share quantity, and acquisition date.
  For employee shares, use documented adjusted basis, including compensation
  already taxed where applicable, rather than assuming a zero purchase price.
- Actual merger cash and AVGO shares received for each lot, before the split.
  Use the completed allocation after proration, not merely the shareholder's
  cash/stock election. Identify fractional-share cash separately.
- The lots and quantities selected for a later AVGO sale.

Use explicit units and preserve fractional-share precision; do not round share
quantities to whole shares or round per-share basis before allocating total basis.

## Acceptance

- Replace the mock basis only when actual lot records are supplied. Clearly
  distinguish mock estimates from calculated basis; never silently substitute
  a stock quote for missing original basis.
- Account for the VMware acquisition completed on November 22, 2023, following
  the applicable treatment in Broadcom's merger Form 8937:
  - Cash-only exchanges generally recognize gain or loss against original basis.
  - Stock-only exchanges generally carry basis into the received AVGO shares.
  - Mixed cash/stock exchanges generally recognize gain, but not loss, limited
    to the applicable cash consideration. Determine the remaining AVGO basis
    from original basis minus cash plus recognized gain, with fractional-share
    cash handled separately as required by the guidance.
  - Use the supported merger-date fair market value where required; do not
    confuse it with original basis or the later AVGO sale price.
  - Apply the rules per tax lot, retaining applicable holding-period information.
- Handle cash in lieu of fractional shares with its allocated basis and gain or
  loss, without treating it twice as merger cash or retained-share basis.
- Apply Broadcom's July 2024 10-for-1 split to retained AVGO shares: multiply
  quantities by ten, divide per-share basis by ten, and preserve total lot basis.
  The split itself must not create taxable gain or loss.
- Allocate basis only to the shares sold from the selected lots. Preserve the
  basis and quantity of unsold shares; reject negative or inconsistent inputs
  and sales exceeding the available quantity.
- Feed the allocated sold-share basis into the existing sale calculation. Keep
  gross proceeds unchanged, calculate estimated sale tax on positive gain, and
  subtract both basis and tax from after-tax profit. Keep merger-year recognized
  gain separate from a later sale so the same gain is not taxed twice.
- Add deterministic tests for cash-only, stock-only, and mixed exchanges;
  mixed-exchange gain limits and unrecognized losses; fractional-share cash;
  split basis preservation; multiple lots and partial sales; missing/invalid
  records; and profitable, break-even, and loss-making later sales. Include a
  worked example whose expected values are checked against the official guidance.

## References

Verify the applicable rules against these forms before implementing:

- [Broadcom tax information and Forms 8937](https://investors.broadcom.com/financial-information/tax-information)
- [VMware merger Form 8937](https://investors.broadcom.com/static-files/7720c4c1-c940-4d9d-800c-66819bfdc7a0)
- [Broadcom stock-split Form 8937](https://investors.broadcom.com/static-files/1ce50ba4-a2f6-45bb-b5b8-1f2e739ea74c)

## Non-Goals

- Brokerage API integration, automatic lot selection, or reconstructing proration.
- A general corporate-action engine or support for other securities/jurisdictions.
- Replacing the existing flat tax-rate estimate with tax-bracket, holding-period
  rate, loss-offset, or tax-return calculations.
- Determining employee compensation basis from payroll records or providing tax advice.
