vigia 1.3.0 adds how pictures are drawn and the update check to the `m` menu, and keeps the menu and the config file in step. The menu groups its settings under five tabs and saves each change as you make it, and an edit you save to the file yourself is applied at once.

The pane also agrees with git in more places, and stays up where it used to go blank. A moved and edited file pairs with the file git would choose, a file that git shows as binary under a diff attribute shows as binary, and a file whose name is not valid UTF-8 shows its own diff. A folder that cannot be entered no longer empties the pane, and a file rewritten with its modification time kept is diffed again.

Building vigia from source now needs Rust 1.100 or newer.
