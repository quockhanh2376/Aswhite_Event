# ASW Event

QR check-in for events: Staff ID (ASWVN + digits) and full name, prizes, lucky draw, Excel export.

1. Run `asw-event.exe` (put a shortcut on the Desktop). The browser opens the admin page with the QR code.
   On first run, Windows Firewall asks: choose **Private networks** → Allow.
2. Participants connect their phone to the **same Wi-Fi** as the laptop, scan the QR code and enter their Staff ID number and full name.
   Each Staff ID can register only once.
3. **Prizes**: add each prize with its value and quantity.
4. **Lucky Draw**: click **Spin** to draw the next prize in order (or the one chosen in *Select Prize*).
   The wheel shows staff names and stops on a random registered staff member.
   Each person can win only once. For a practice spin, click **Skip (test)** on the result: nothing is recorded.
   If the winner is not present, click **Skip (absent)**: the win is undone and the person is left out of later draws.
   Prizes are drawn in the order of the Prizes list (use ↑ ↓ to reorder, ✕ to delete an undrawn prize).
   **Spins** per prize (default 1): with 2 or more, the wheel nearly stops, then spins again before the result.
   **Reset** clears all draw results (a dated `.bak` copy is kept). **Settings** sets the event title and the background image.
   **Fullscreen** for the TV. The staff list scrolls by itself and greets each new registration.
   **Settings** also holds the event Wi-Fi (SSID + password, shown above the QR codes with a Wi-Fi join QR)
   and "Winner can spin the next prize from their phone": the latest winner's phone then shows a Spin button.
   **Registration**: close it by hand, or click the timer to close it automatically after N minutes.
   **Test staff**: the first run adds 50 test staff (ASWVN99001–ASWVN99050) to try the draw.
   Before the event, open **Settings → Remove test staff** (their draw results go too). "Add 50 test staff" adds them back.
5. **Export Excel**: sheet *Participants* (with a Note column showing prizes won) and sheet *Winners*.

Data is kept as text files next to the exe: `asw-event-data.txt`, `asw-event-prizes.txt`, `asw-event-winners.txt`, `asw-event-absent.txt`, `asw-event-title.txt`.
The admin page only opens on the laptop itself.
