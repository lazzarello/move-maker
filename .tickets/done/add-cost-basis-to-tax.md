# Add cost basis to tax calculation

## Goal

Use a mock cost basis constant to calculate tax owed on a sale. Adjust profit accordingly. Use an estimate of the cost basis based on the price
of VMware in 2023 before the Broadcom acquisition.

## Acceptance

Cost basis can be input as a single value constant in the source code and the profit and tax output will be adjusted.
It can also be input as a list of values from many transactions.

## Implemented mock and input convention

- Reference period: **November 2023**, before the acquisition completed on
  **2023-11-22**. The intended pre-completion reference day is **2023-11-21**,
  but the exact daily closing row has **not** been verified; do not treat that
  date/price pair as verified.
- Mock price: **USD 142.48**, shown as both adjusted and real price in Digrin's
  November 2023 historical table: https://www.digrin.com/stocks/detail/VMW/price .
  This is a reported historical market price, not the $142.50 merger cash payment.
  Completion date source: Broadcom's SEC 8-K,
  https://www.sec.gov/Archives/edgar/data/1730168/000114036123054354/ef20015100_form8k.htm .
- Rationale: use the reported final-period VMware price as the requested simple
  source-configured estimate. The code deliberately assumes **$142.48 per sold
  AVGO share solely for this mock**. It does not establish a real VMware-to-AVGO
  basis conversion, account for cash consideration, exchange ratios, subsequent
  splits, or actual purchase lots. Replace it with actual allocated basis before
  using the result for tax decisions.
- All monetary inputs are whole **USD cents**. The caller multiplies the mock
  per-share amount (14,248 cents) by half the configured `shares` in
  `settings.json` (rounded down), not the full holding.
  The calculation accepts `&[TOTAL_SOLD_BASIS_CENTS]` for a single constant or a
  slice of transaction cost amounts, each already allocated to shares in this
  sale. These are total amounts, not per-share prices or unsold portfolio basis.
  An empty slice or `[0]` gives zero basis. Negative inputs are rejected.
- Gross sale value remains shares sold × current price. Tax is 15% of positive
  gain only, rounded once after aggregating basis to the nearest cent (ties up).
  After-tax profit subtracts both sold-share basis and tax. Losses stay negative,
  incur zero tax, and are displayed with the minus sign before the dollar sign.
- No lot selection, acquisition accounting, or tax credits;
  the flat rate is configured by `TAX_PERCENT` and remains an estimate.
