; SPDX-License-Identifier: MIT
; Starter menus offer only commands with runtime handlers.
Menu MAIN
    Title Imperator lobby
    OptionWidth 28
    HeaderFile Rip\Max_Main RIP
    Link_Menu MESSAGE "" "M Message desk"
    Link_Menu FILE "" "F File desk"
    Link_Menu CHANGE "" "C Account settings"
    Link_Menu READER "" "O Offline reader"
    Link_Menu CHAT "" "/ Chat and help"
    NoDsp Link_Menu CHAT "" "H Chat and help"
    Link_Menu SYSOP Sysop "# Operator desk"
    Link_Menu MEX Sysop "$ MEX samples"
    Userlist "" "U Caller list"
    Mex M\Stats "" "S Call statistics"
    NoDsp Statistics "" ""
    Display_File Misc\YellReq "" "Y Page the operator"
    NoDsp Yell "" "Y"
    Display_File Misc\Bulletin "" "B Bulletins"
    Version "" "V Server version"
    Display_File Hlp\Main "" "? Help"
    Goodbye "" "G Sign off"
End Menu

Menu MESSAGE
    Title Message desk
    OptionWidth 36
    HeaderFile :M\HeadMsg Novice Regular Expert RIP
    NoRIP Msg_Area "" "A Choose a message area"
    RIP Mex M\MsgArea "" "A Choose a message area"
    NoDsp RIP Msg_Area "" ""
    Msg_Area "" "] Next message area"
    Msg_Area "" "[ Previous message area"
    Read_Next "" "N Read next message"
    Read_Previous "" "P Read previous message"
    Msg_Current "" "* Reread this message"
    Read_Original "" "- Read the original"
    Read_Reply "" "+ Read the reply"
    Read_Nonstop "" "= Read without pausing"
    NoDsp Same_Direction "" "|"
    NoDsp Read_Individual "" "0"
    NoDsp Read_Individual "" "1"
    NoDsp Read_Individual "" "2"
    NoDsp Read_Individual "" "3"
    NoDsp Read_Individual "" "4"
    NoDsp Read_Individual "" "5"
    NoDsp Read_Individual "" "6"
    NoDsp Read_Individual "" "7"
    NoDsp Read_Individual "" "8"
    NoDsp Read_Individual "" "9"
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
    Msg_Edit_User Sysop "@ Edit the author's account"
    Msg_Kludges Sysop "! Show or hide kludge lines"
    Leave_Comment "" "C Leave a private comment"
    Local Display_File Hlp\Msg "" "? Help"
    Matrix Display_File Hlp\Mail "" "? Help"
    Echo Display_File Hlp\Echo "" "? Help"
    Conf Display_File Hlp\Msg "" "? Help"
    Return "" "B Back to lobby"
End Menu

Menu FILE
    Title File desk
    OptionWidth 28
    HeaderFile :M\HeadFile Novice Regular Expert RIP
    Display_File Hlp\FileHelp "" "? About file areas"
    NoDsp Display_File Hlp\FileHelp "" "I About file areas"
    NoRIP File_Area "" "A Choose a file area"
    RIP Mex M\FileArea "" "A Choose a file area"
    NoDsp RIP File_Area "" ""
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
    File_Kill Sysop "K Delete a file"
    File_Hurl Sysop "W Move a file"
    File_Override Sysop "O Override the path"
    Mex M\Stats "" "S Call statistics"
    NoDsp Statistics "" ""
    Return "" "B Back to lobby"
End Menu

Menu CHANGE
    Title Account settings
    OptionWidth 28
    HeaderFile :M\HeadChg
    Chg_Password "" "P Change password"
    Chg_Charset "" "U Character encoding"
    Chg_Colour "" "C ANSI colours"
    Chg_Help "" "H Menu detail"
    Chg_Video "" "V Display mode"
    Chg_Editor "" "E Message editor"
    Chg_Hotkeys "" "T Toggle hotkeys"
    Chg_Ssh_Keys "" "K Manage SSH keys"
    Chg_City "" "L Change location"
    Chg_Userlist "" "A Caller list visibility"
    Chg_Phone "" "N Telephone number"
    Chg_Width "" "W Screen width"
    Chg_Length "" "S Screen length"
    Chg_Tabs "" "X Tab expansion"
    Chg_Nulls "" "0 NUL padding"
    Chg_More "" "M More prompts"
    Chg_Clear "" "Z Screen clearing"
    Chg_IBM "" "I IBM characters"
    Chg_RIP "" "R RIP graphics"
    Chg_FSR "" "F Full-screen reader"
    Chg_Language "" "G Language"
    Chg_Protocol "" "D Default protocol"
    Chg_Archiver "" "Y Archive format"
    Display_File Hlp\Change "" "? Help"
    Return "" "B Back to lobby"
End Menu

Menu CHAT
    Title Chat and help
    OptionWidth 28
    HeaderFile :M\HeadChat
    Yell "" "P Request the operator"
    Who_Is_On "" "W Who is on"
    Chat_Page "" "N Page a node"
    Chat_Pvt "" "A Answer a chat page"
    Chat_CB "" "C Join a CB channel"
    Chat_Toggle "" "T Toggle chat availability"
    Display_File Hlp\Contents "" "H Getting started"
    Display_File Misc\ChatHelp "" "? Help"
    Mex M\Class "" "L Access classes"
    Return "" "B Back to lobby"
End Menu

Menu READER
    Title Offline reader
    HeaderFile Misc\OLR_Hdr
    OptionWidth 34
    Msg_Tag "" "T Tag message areas"
    Msg_Browse "" "D Download a QWK packet"
    Msg_Upload_QWK "" "U Upload offline replies"
    Chg_Protocol "" "P Transfer protocol"
    Chg_Archiver "" "A Archive format"
    Msg_Restrict "" "R Set browse date filter"
    Display_File Hlp\OLR "" "? Help"
    Return "" "M Back to lobby"
    Goodbye "" "G Sign off"
End Menu

Menu MEX
    Title MEX samples
    HeaderFile Misc\MexInfo
    OptionWidth 28
    Mex M\Userlist Sysop "1 Caller list"
    Mex M\Callers Sysop "2 Recent calls"
    Mex M\ChgDOB Sysop "3 Change birth date"
    Mex M\ChgSex Sysop "4 Change gender"
    Mex M\Card Sysop "5 Play twenty-one"
    Mex M\Dir Sysop "6 List current file area"
    Mex M\Class Sysop "8 Access classes"
    Mex M\LastRd Sysop "9 Message position"
    Mex M\MexChat Sysop "C Answer a chat page"
    Mex M\Taglist Sysop "D Download queue"
    NoDsp Userlist Sysop ""
    NoDsp File_Raw Sysop ""
    NoDsp Chat_Pvt Sysop ""
    Return Sysop "M Back to lobby"
    Goodbye Sysop "G Sign off"
End Menu

Menu SYSOP
    Title Operator desk
    OptionWidth 28
    User_Editor Sysop "E Edit an account"
    Return "" "B Back to lobby"
End Menu
