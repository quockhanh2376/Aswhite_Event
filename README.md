# ASW Event

Tool check-in bằng QR: Staff ID + Họ và tên, export Excel.

1. Chạy `asw-event.exe` (có thể để shortcut ngoài Desktop). Trình duyệt sẽ mở trang có mã QR.
   Lần đầu Windows hỏi tường lửa: chọn **Private networks** → Allow.
2. Người dùng kết nối điện thoại vào **cùng Wi-Fi** với laptop, quét QR, rồi nhập Staff ID và Họ và tên.
3. Bấm **Export Excel** để tải file `.xlsx` tổng hợp.

Dữ liệu được lưu dạng text trong `asw-event-data.txt`, cùng thư mục với exe.
Trang admin (QR, danh sách, export) chỉ mở được trên chính laptop đó.
