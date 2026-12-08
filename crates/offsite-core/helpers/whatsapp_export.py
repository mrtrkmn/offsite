"""Optional helper: runs WhatsApp-Chat-Exporter with the backup password on stdin.

Needs Python and `pip install whatsapp-chat-exporter iphone_backup_decrypt`.
The exporter only asks for the password interactively. This wrapper answers
that prompt with the password Offsite read from the keychain, so the export
can run from a schedule and the password is never put on a command line.
"""

import getpass
import sys

password = sys.stdin.readline().rstrip("\n")
getpass.getpass = lambda *args, **kwargs: password
sys.argv = ["wtsexporter", *sys.argv[1:]]
from Whatsapp_Chat_Exporter.__main__ import main

main()
