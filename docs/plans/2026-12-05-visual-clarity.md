# Visual clarity pass

Status: done on 2026-12-05. Steps 1 to 3 are built, tested and checked in the preview; step 4's wording was read and needs no change.

## What was wrong

The colours, type and spacing are already close to Linear's: a near-black ground, hairline
borders, one muted accent. What makes the app unclear is the layout:

1. Over the library, history, downloads and settings, the top bar still shows the web page's
   address, back and reload. That says "you are on example.com" while you are not.
2. Each section had its own way back: "Back to browsing" in settings and downloads, nothing in
   history or the library. Settings also repeated its own name in its side list.

## The rule

The top bar says where you are.

- On a page: the address bar, as now.
- In a section: a header of the same height (so the page underneath never moves) with a
  breadcrumb: `← Example Domain / Library`. The first part goes back to that tab. On the right,
  a quiet hint: `Esc to go back`.
- Esc leaves a section: the player goes back to the library, anything else to the page. Not
  while typing in a field, and not while a video is full screen.
- The section's own "Back to browsing" links are gone.

## Next steps

1. (Written) Section header, Esc, and the removed back links.
2. (Written) Library: the playlist list is a second side rail next to the app's own. Fold it into a
   row of filter chips above the grid ("All videos · Evenings · Long ones · + New playlist").
3. (Written) Settings: its own name is no longer repeated in its menu, and the page starts
   at the menu instead of centring in the space left. Seen on screen: the cards
   already end in their button, so a footer band would add chrome, not clarity. Not done.
4. Empty states: history, downloads and the library already have one; check their wording
   on screen.
