# Brother DCP-1610W setup guide

How to put the printer on Wi-Fi and set its address, using the printer's buttons, its web page, or Printer Control Center. Menu names below are from the DCP-1610W; other firmware may word them slightly differently.

## Before you start

- **2.4 GHz only.** The printer can't see 5 GHz networks. If your router uses one name for both bands, give the printer its own 2.4 GHz network. On a phone hotspot: Android → Hotspot → AP band → 2.4 GHz; iPhone → Personal Hotspot → turn on Maximize Compatibility.
- **WPA2 security.** WPA3-only networks may fail. "WPA2/WPA3" mixed mode works.
- Keep the network name plain: no emoji.

## The buttons

| Button | Does |
|---|---|
| ▲ / ▼ | Move through a list, or change a letter or number |
| OK | Select, confirm, move to the next character |
| Back | Up one level |
| Stop/Exit | Leave the menu (saves what you confirmed) |

Press **Menu** to open the menu. Network settings live under **Network**, which shows **WLAN** and **Network Reset**. Leave Network Reset alone unless you want to erase every network setting.

## Join a Wi-Fi network

**With the buttons**

1. Menu → Network → **WLAN** → **Setup Wizard** → OK. Answer **Yes** if it asks to enable WLAN.
2. Pick your network with ▲ / ▼ → OK.
3. Type the password: hold ▲ / ▼ to reach each character, press **OK** to move to the next one, then confirm.
4. Wait for **Connected**.

**With WPS (no typing).** Press the WPS button on your router, then within two minutes choose WLAN → **WPS/Push Button** on the printer.

**Check it:** WLAN → **WLAN Status** shows the connection and signal.

If your network isn't in the list: move closer, check it's 2.4 GHz, keep a hotspot's settings screen open so the phone doesn't sleep it, then run Setup Wizard again.

## Set the IP address

Menu → Network → WLAN → **TCP/IP** → **Boot Method**:

| Method | What it does | Use it? |
|---|---|---|
| **Auto** | Tries DHCP, then BOOTP and RARP. Factory default. | Yes: the router assigns the address |
| **DHCP** | Asks the router for an address | Yes: same as Auto |
| **Static** | You type the IP, mask and gateway; they never change | Yes: for a fixed address |
| BOOTP, RARP | Old methods for special servers | No |

For **Static**, go back to the TCP/IP list and set:

- **IP Address**: unused, in your router's range, e.g. `192.168.1.50`
- **Subnet Mask**: usually `255.255.255.0`
- **Gateway**: your router, e.g. `192.168.1.1`

To type an address: ▲ / ▼ changes the current number, OK moves to the next of the four parts.

**Finding the right numbers.** On a phone on the same Wi-Fi: Android → Settings → Wi-Fi → tap the network; iPhone → Settings → Wi-Fi → ⓘ. Keep the first three parts of the phone's IP and choose a different last number outside the router's DHCP range (numbers above 200 are often free). Use the phone's subnet mask, and its router address as the gateway.

**Prefer Auto when:**

- **You're on a phone hotspot.** Android often picks a new address range each time the hotspot starts, so a static address stops working.
- **Your router can reserve an address.** A DHCP reservation for the printer's MAC address (shown on the network report) keeps it fixed and keeps all addresses managed in one place.

## Find the printer's address

- On the printer: WLAN → **WLAN Status**, or print the **Network Configuration** report (Menu → Print Reports).
- From a Mac on the same network: `dns-sd -B _http._tcp` lists it as "Brother DCP-1610W series".

## The printer's web page

Open `http://<printer-ip>` in any browser. Network settings are under **Network → Wireless**: *TCP/IP (Wireless)* for the address, *Wireless (Personal)* for the network name and password.

**Admin password.** There's no username, only a password.

- If the page shows "Please configure the password", none is set: go to **Administrator → Login Password** and set one.
- The factory default on this generation is `initpass`.
- If you forget it: Menu → Network → **Network Reset**. This also clears Wi-Fi and IP settings, so rejoin with Setup Wizard afterwards.

## Scan a document to text

The DCP-1610W scans one page at a time on its glass. It has no document feeder, and it doesn't support standard network scanning (AirScan or eSCL), so use Brother's software:

- **Phone:** Brother iPrint&Scan → Scan. Save as JPEG or PDF.
- **Mac:** install Brother's DCP-1610W scanner driver, then use Image Capture.

Then, in Printer Control Center: **Scan to text** → choose the file → pick the language → **Read text**. Copy the text, or download the searchable PDF.

For better results: scan at 300 dpi, keep the page flat and straight, and pick the right language. Thai and English together is the default.

## VLANs

The printer can't tag VLANs. Put it on a VLAN from the router or access point side:

1. Create a 2.4 GHz network (e.g. `Printers`) and map it to the VLAN.
2. Join the printer to that network.
3. Allow phones on other VLANs to reach the printer: TCP 9100 (printing), 631 (IPP), 80 (web page), UDP 161 (status). Port 54921 is Brother scanning.
4. Phones find printers over mDNS, which doesn't cross VLANs. Turn on an mDNS reflector on the router, or type the printer's IP into the app.

## Known firmware weakness

On firmware dated 2014, the web page's login can be bypassed: a failed login still hands back a working session cookie. The admin password only stops a normal browser. Printer Control Center refuses failed logins, but anyone on the same network with basic tools can still change settings. Keep the printer on a network you trust, check Brother's support site for a firmware update, and consider **Network → Security → IP Filter** on the web page to limit which addresses can reach it.

## Troubleshooting

| Problem | Try |
|---|---|
| Network not listed | 2.4 GHz? Phone hotspot awake? Move closer. |
| "Connected" but no IP | Boot Method → Auto; restart the router or hotspot |
| Lost after changing IP | WLAN Status shows the current address; open the app with that address |
| Web page asks for an unknown password | Network Reset, then use `initpass` |
| Phone app can't find the printer | Same Wi-Fi? Different VLAN? Type its IP into the app. |
