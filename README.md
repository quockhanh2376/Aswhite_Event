# ASW Event

QR check-in for events: Staff ID (ASWVN + digits) and full name, prizes, lucky draw, Excel export.

1. Run `asw-event.exe` (put a shortcut on the Desktop). The browser opens the admin page with the QR code.
   On first run, Windows Firewall asks: choose **Private networks** → Allow.
2. Participants connect their phone to the **same Wi-Fi** as the laptop, scan the QR code and enter their Staff ID number and full name.
   Each Staff ID can register only once.
   Or click **Import/Export → Import from Excel** above the staff list to add people from an `.xlsx` file (Staff ID and full name columns); check the preview, then confirm.
   If the file also has a prize table (Giải / Mệnh giá / Số lượng, on any sheet), its prizes are imported too; **Import prizes** adds only prizes.
   With several prize tables (sheets "Game 1", "Game 2", …) each one goes into its own game.
   **Game 1 / Game 2 / +** (Prizes header, up to 9 games): each game has its own staff list, prizes and winners, so a Game 1 winner can win again in Game 2. Phones register for the selected game. Export Result covers all games.
3. **Prizes**: add each prize with its value and quantity.
4. **Lucky Draw**: click **Spin** to draw the next prize in order (or the one chosen in *Select Prize*).
   The wheel shows staff names and stops on a random registered staff member.
   Each person can win only once. For a practice spin, click **Skip (test)** on the result: nothing is recorded.
   If the winner is not present, click **Skip (absent)**: the win is undone and the person is left out of later draws.
   Prizes are drawn in the order of the Prizes list (use ↑ ↓ to reorder, ✕ to delete an undrawn prize).
   **Spins** per prize (default 1): with 2 or more, each spin runs about 9 s and nearly stops, then takes off again before the result. The last two prizes in the list get a longer finish with a drumroll, and the top prize (last in the list) also dims the screen and counts down 10…0 in the middle of the wheel. Phones show the winner only once the wheel has stopped.
   **Reset** clears all draw results (a dated `.bak` copy is kept). **Settings** sets the event title and the background image.
   **Full** for the TV (**Background**, the other half of that button, shows only the background). The staff list scrolls by itself and greets each new registration.
   **Settings** also holds the event Wi-Fi (SSID + password, shown above the QR codes with a Wi-Fi join QR)
   and "Winner can spin the next prize from their phone": the latest winner's phone then shows a Spin button.
   **Registration**: close it by hand, or click the timer to close it automatically after N minutes.
   **Test staff**: the first run adds 50 test staff (ASWVN99001–ASWVN99050) to try the draw.
   Before the event, open **Settings → Remove test staff** (their draw results go too). "Add 50 test staff" adds them back.
   Closing the organiser page (all its tabs) or the whole browser quits the app within about 20 seconds; run the exe again to continue, all data is kept.
   **Import/Export → Export staff list** (Registered Staff) saves the people now registered in the selected game.
5. **Export Result**: sheet *Participants* (with a Note column showing prizes won) and sheet *Winners*.

All data (staff, prizes, winners, settings, background, music) is kept in the folder `asw-event-data` next to the exe. Move or copy both together. Loose `asw-event-*` files from earlier versions are moved into it at the first start.
The **speaker button** next to Settings turns the background music (YouTube and file) off and on again at once, for the MC; draw sounds stay on.
**Network check** (under the QR code) turns green once a phone has opened the registration page, lets you choose the network when the computer has several, and the QR code follows a change of address by itself.
The admin page only opens on the laptop itself.
**Settings → Pre-event test**: run it at the venue. On a temporary copy of the data it registers 100 simulated phones, draws every prize that is left and makes the Excel file; you then confirm a real phone, the sound and the TV picture. The real lists are not changed.
