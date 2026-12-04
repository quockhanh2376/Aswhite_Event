# ASW Event

QR check-in for events: Staff ID (ASWVN + digits) and full name, prizes, lucky draw, Excel export.

1. Run `asw-event.exe` (put a shortcut on the Desktop). The browser opens the admin page with the QR code.
   On first run, Windows Firewall asks: choose **Private networks** → Allow.
2. Participants connect their phone to the **same Wi-Fi** as the laptop, scan the QR code and enter their Staff ID number and full name.
   Each Staff ID can register only once.
3. **Prizes**: add each prize with its value and quantity.
4. **Lucky Draw**: pick a prize and click **Spin**. Nobody wins the same prize twice; tick
   "Previous winners can win again" to let earlier winners into the draw.
   If the winner is not present, click **Skip (absent)**: the win is undone, the person is marked Absent
   and left out of later draws, then spin again.
5. **Export Excel**: sheet *Participants* (with a Note column showing prizes won) and sheet *Winners*.

Data is kept as text files next to the exe: `asw-event-data.txt`, `asw-event-prizes.txt`, `asw-event-winners.txt`.
The admin page only opens on the laptop itself.
