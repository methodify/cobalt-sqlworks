title: Sign in
tile: key
summary: Choose between SQL logins, Windows Authentication, and Microsoft Entra, and know where Cobalt keeps your secrets.

---

Under **Authentication** in the connection dialog, choose how you prove who you are. Which ones work depends on the server.

| Choice | Use it for |
|---|---|
| **SQL Login** | A user name and password that the database server keeps |
| **Windows Authentication** | A SQL Server in your organization's domain, or on your own computer. Windows only. |
| **Microsoft Entra ID (browser sign-in)** | Azure SQL and Fabric, with your work account and multifactor authentication |
| **Microsoft Entra ID (device code)** | The same, when a browser can't open on this computer |
| **Azure CLI (az login)** | The account that you already use with the `az` command |
| **Entra service principal** | An application's own account, with a secret or a certificate |
| **Managed identity (Azure VM / App Service)** | Cobalt running on an Azure machine that has an identity |

## Sign in with Microsoft Entra

1. Choose **Microsoft Entra ID (browser sign-in)**.
2. If you have more than one account, enter the one you want under **Account hint**. If your account is a guest in another organization, enter that organization's domain or ID under **Tenant**.
3. Connect. Your browser opens, and you sign in there. Cobalt never sees your password.

After that, Cobalt renews the sign-in without asking until your organization's policy ends it.

Connections that name the same account and tenant share one sign-in. Different accounts stay signed in side by side.

### If your organization asks for approval

Some organizations let only an administrator approve new applications. If you see that message, ask your administrator to approve **Cobalt SQL Works**. After the **Fabric** sidebar gets the same answer, it has **Copy admin consent link**, for a link that you can send.

Your organization can also use its own app registration. Enter its ID under **Entra client ID** in **Settings > Connections**.

## Use a service principal

Enter the **Tenant**, the **Client ID**, and either the **Client secret** or a **Certificate (.pem)**. The PEM file holds the certificate and its unencrypted RSA private key, as `az ad sp create-for-rbac --create-cert` writes it.

## Where passwords are kept

If you turn on **Remember**, Cobalt keeps the password in your system's own store: Windows Credential Manager, the macOS keychain, or the Secret Service on Linux. Passwords are never in Cobalt's settings or connection files. Entra sign-ins are kept the same way.

If you don't turn on **Remember**, Cobalt asks for the password when it connects.

A service principal's secret, and the password or passphrase of an SSH server, are always kept there when you save the connection.

> **Linux without a keyring:** if the desktop has no Secret Service, Cobalt keeps secrets in the file `secrets.json` in its data folder. The file isn't encrypted, so install a keyring if other people can read your files.
