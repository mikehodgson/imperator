; SPDX-License-Identifier: MIT
; Starter menus offer only commands with runtime handlers.
Menu MAIN
    Title Imperator lobby
    OptionWidth 28
    HeaderFile Rip\Lobby RIP
    Link_Menu MESSAGE "" "M Message desk"
    Link_Menu FILE "" "F File desk"
    Link_Menu CHANGE "" "C Account settings"
    Link_Menu CHAT "" "H Chat and help"
    Link_Menu SYSOP Sysop "O Operator desk"
    Userlist "" "U Caller list"
    Statistics "" "S Call statistics"
    Version "" "V Server version"
    Goodbye "" "G Sign off"
End Menu

Menu MESSAGE
    Title Message desk
    OptionWidth 36
    Msg_Area "" "A Choose a message area"
    Msg_Area "" "] Next message area"
    Msg_Area "" "[ Previous message area"
    Read_Next "" "N Read next message"
    Read_Previous "" "P Read previous message"
    Read_Individual "" "R Read by message number"
    Msg_Browse "" "V Browse messages"
    Msg_List "" "L List messages"
    Msg_Scan "" "S Scan for personal mail"
    Msg_Inquire "" "I Search this area"
    Msg_Checkmail "" "K Read personal mail"
    Msg_Tag "" "T Tag message areas"
    Msg_Restrict "" "D Set browse date filter"
    Msg_Enter "" "E Enter a message"
    Msg_Upload "" "O Upload message text"
    Msg_Upload_QWK "" "Q Upload offline replies"
    Msg_Download_Attach "" "J Download attachment"
    Msg_Xport Sysop "Z Export message to a text file"
    Msg_Reply "" "Y Reply to the selected message"
    Msg_Reply_Area . "" "$ Reply in another area"
    Msg_Forward "" "F Forward the selected message"
    Msg_Change "" "H Change the selected message"
    Msg_Kill "" "X Delete the selected message"
    Msg_Hurl Sysop "W Move the selected message"
    Msg_Unreceive Sysop "U Mark the message unreceived"
    Leave_Comment "" "C Leave a private comment"
    Return "" "B Back to lobby"
End Menu

Menu FILE
    Title File desk
    OptionWidth 28
    Display_File Hlp\Files "" "I About file areas"
    File_Area "" "A Choose a file area"
    File_Area "" "] Next file area"
    File_Area "" "[ Previous file area"
    File_Titles "" "T List file titles"
    File_Raw "" "R List directory"
    File_NewFiles "" "N Scan for new files"
    File_Contents "" "C List archive contents"
    File_Locate "" "L Locate files"
    File_View "" "V View text or archive"
    File_Tag "" "G Download queue"
    File_Download "" "D Download files"
    File_Upload "" "U Upload files"
    Return "" "B Back to lobby"
End Menu

Menu CHANGE
    Title Account settings
    OptionWidth 28
    Chg_Password "" "P Change password"
    Chg_Charset "" "U Character encoding"
    Chg_Colour "" "C ANSI colours"
    Chg_Help "" "H Menu detail"
    Chg_Video "" "V Display mode"
    Chg_Editor "" "E Message editor"
    Chg_Ssh_Keys "" "K Manage SSH keys"
    Chg_City "" "L Change location"
    Chg_Userlist "" "A Caller list visibility"
    Return "" "B Back to lobby"
End Menu

Menu CHAT
    Title Chat and help
    OptionWidth 28
    Yell "" "P Request the operator"
    Who_Is_On "" "W Who is on"
    Chat_Page "" "N Page a node"
    Chat_Pvt "" "A Answer a chat page"
    Chat_CB "" "C Join a CB channel"
    Chat_Toggle "" "T Toggle chat availability"
    Display_File Hlp\Contents "" "H Getting started"
    Mex M\Class "" "L Access classes"
    Return "" "B Back to lobby"
End Menu

Menu SYSOP
    Title Operator desk
    OptionWidth 28
    User_Editor Sysop "E Edit an account"
    Return "" "B Back to lobby"
End Menu
